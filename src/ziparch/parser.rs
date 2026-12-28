//! EOCD/ZIP64 tail and Central Directory parsing.

use super::*;

impl ZipArchive {
    /// Parse only the tail (EOCD / central directory). `reader` may fetch bytes
    /// on demand. Entries are returned with `header_verified = false` and
    /// estimated data offsets; call [`resolve_local_header`] before extracting.
    pub fn parse_tail<R: Read + Seek>(reader: &mut R, file_len: u64) -> Result<Self, ZipError> {
        if file_len < EOCD_MIN_LEN {
            return Err(ZipError::EocdNotFound);
        }

        // --- Tail read: EOCD search window ---------------------------------
        let window_len = file_len.min(TAIL_WINDOW);
        let window_start = file_len - window_len;
        let mut tail = vec![0u8; window_len as usize];
        reader.seek(SeekFrom::Start(window_start))?;
        reader.read_exact(&mut tail)?;

        let eocd_idx = find_eocd(&tail).ok_or(ZipError::EocdNotFound)?;
        let eocd = &tail[eocd_idx..eocd_idx + EOCD_MIN_LEN as usize];
        let eocd_abs = window_start + eocd_idx as u64;

        let mut entries_total = le_u16(eocd, 10) as u64;
        let mut cd_size = le_u32(eocd, 12) as u64;
        let mut cd_offset = le_u32(eocd, 16) as u64;

        // --- Optional ZIP64 EOCD locator + record -------------------------
        if entries_total == SENTINEL_16 as u64
            || cd_size == SENTINEL_32 as u64
            || cd_offset == SENTINEL_32 as u64
        {
            if eocd_abs < ZIP64_LOCATOR_LEN {
                return Err(ZipError::Corrupt(
                    "ZIP64 locator missing before EOCD".into(),
                ));
            }
            let mut loc = [0u8; ZIP64_LOCATOR_LEN as usize];
            reader.seek(SeekFrom::Start(eocd_abs - ZIP64_LOCATOR_LEN))?;
            reader.read_exact(&mut loc)?;
            if le_u32(&loc, 0) != ZIP64_LOCATOR_SIG {
                return Err(ZipError::Corrupt(
                    "ZIP64 locator signature not found before EOCD".into(),
                ));
            }
            let z64_offset = le_u64(&loc, 8);
            let mut z64 = [0u8; ZIP64_EOCD_MIN_LEN as usize];
            reader.seek(SeekFrom::Start(z64_offset))?;
            reader.read_exact(&mut z64)?;
            if le_u32(&z64, 0) != ZIP64_EOCD_SIG {
                return Err(ZipError::Corrupt(
                    "ZIP64 end of central directory signature mismatch".into(),
                ));
            }
            entries_total = le_u64(&z64, 32);
            cd_size = le_u64(&z64, 40);
            cd_offset = le_u64(&z64, 48);
        }

        // --- Read the whole central directory (contiguous) -----------------
        if cd_offset.checked_add(cd_size).is_none_or(|e| e > file_len) {
            return Err(ZipError::Corrupt(format!(
                "central directory [{cd_offset}..{}) lies outside file of size {file_len}",
                cd_offset.saturating_add(cd_size)
            )));
        }
        let cd_len = usize::try_from(cd_size)
            .map_err(|_| ZipError::Corrupt("central directory too large".into()))?;
        let mut cd = vec![0u8; cd_len];
        reader.seek(SeekFrom::Start(cd_offset))?;
        reader.read_exact(&mut cd)?;

        let mut entries = Vec::with_capacity(entries_total.min(1_000_000) as usize);
        let mut pos = 0usize;
        for index in 0..entries_total {
            if pos + CDH_LEN > cd.len() {
                return Err(ZipError::Corrupt(format!(
                    "central directory truncated at entry {index}"
                )));
            }
            if le_u32(&cd, pos) != CDH_SIG {
                return Err(ZipError::Corrupt(format!(
                    "bad central directory header signature at entry {index}"
                )));
            }
            let flags = le_u16(&cd, pos + 8);
            let compression_method = le_u16(&cd, pos + 10);
            let crc32 = le_u32(&cd, pos + 16);
            let mut compressed_size = le_u32(&cd, pos + 20) as u64;
            let mut uncompressed_size = le_u32(&cd, pos + 24) as u64;
            let name_len = le_u16(&cd, pos + 28) as u64;
            let extra_len = le_u16(&cd, pos + 30) as u64;
            let comment_len = le_u16(&cd, pos + 32) as usize;
            let mut local_header_offset = le_u32(&cd, pos + 42) as u64;

            let name_start = pos + CDH_LEN;
            let extra_start = name_start + name_len as usize;
            let comment_start = extra_start + extra_len as usize;
            let next = comment_start + comment_len;
            if next > cd.len() {
                return Err(ZipError::Corrupt(format!(
                    "central directory variable fields truncated at entry {index}"
                )));
            }

            let filename = String::from_utf8_lossy(&cd[name_start..extra_start]).into_owned();
            let extra = &cd[extra_start..comment_start];

            // ZIP64 extended information extra field (header id 0x0001).
            if uncompressed_size == SENTINEL_32 as u64
                || compressed_size == SENTINEL_32 as u64
                || local_header_offset == SENTINEL_32 as u64
            {
                apply_zip64_extra(
                    extra,
                    &mut uncompressed_size,
                    &mut compressed_size,
                    &mut local_header_offset,
                )?;
            }

            if flags & 0x1 != 0 {
                return Err(ZipError::Unsupported(format!(
                    "entry '{filename}' is encrypted"
                )));
            }

            // Estimate until the local header is resolved: the local header is
            // 30 bytes + filename + extra field; local name/extra lengths are
            // usually identical to the central directory ones.
            let estimated_data_offset =
                local_header_offset.saturating_add(LFH_LEN + name_len + extra_len);

            entries.push(ZipEntry {
                filename,
                flags,
                compression_method,
                crc32,
                compressed_size,
                uncompressed_size,
                local_header_offset,
                compressed_data_offset: estimated_data_offset,
                header_verified: false,
            });
            pos = next;
        }

        Ok(Self {
            entries,
            central_directory_offset: cd_offset,
            central_directory_size: cd_size,
        })
    }
}

fn find_eocd(tail: &[u8]) -> Option<usize> {
    if tail.len() < EOCD_MIN_LEN as usize {
        return None;
    }
    let last = tail.len() - EOCD_MIN_LEN as usize;
    for idx in (0..=last).rev() {
        if le_u32(tail, idx) == EOCD_SIG {
            let comment_len = le_u16(tail, idx + 20) as usize;
            // EOCD must end exactly at EOF (comment length covers the tail).
            if idx + EOCD_MIN_LEN as usize + comment_len == tail.len() {
                return Some(idx);
            }
        }
    }
    None
}

fn apply_zip64_extra(
    extra: &[u8],
    uncompressed_size: &mut u64,
    compressed_size: &mut u64,
    local_header_offset: &mut u64,
) -> Result<(), ZipError> {
    let mut i = 0usize;
    while i + 4 <= extra.len() {
        let id = le_u16(extra, i);
        let len = le_u16(extra, i + 2) as usize;
        let body_start = i + 4;
        let body_end = body_start + len;
        if body_end > extra.len() {
            break;
        }
        if id == 0x0001 {
            let body = &extra[body_start..body_end];
            let mut p = 0usize;
            let mut take_u64 = |dst: &mut u64| -> Result<(), ZipError> {
                if p + 8 > body.len() {
                    return Err(ZipError::Corrupt("ZIP64 extra field truncated".into()));
                }
                *dst = le_u64(body, p);
                p += 8;
                Ok(())
            };
            if *uncompressed_size == SENTINEL_32 as u64 {
                take_u64(uncompressed_size)?;
            }
            if *compressed_size == SENTINEL_32 as u64 {
                take_u64(compressed_size)?;
            }
            if *local_header_offset == SENTINEL_32 as u64 {
                take_u64(local_header_offset)?;
            }
            return Ok(());
        }
        i = body_end;
    }
    Ok(())
}

pub(super) fn le_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

pub(super) fn le_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

pub(super) fn le_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}
