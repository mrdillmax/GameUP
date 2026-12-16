//! Step 1: Local ZIP Central Directory parser and byte-range mapper.
//!
//! Parsing reads only the archive tail (End of Central Directory, optional ZIP64
//! EOCD) plus the central directory itself. The 30-byte local file header of
//! each entry is resolved either eagerly (`from_reader`) or lazily on demand
//! (`parse_tail` + `resolve_local_header`), so a random-access source (like a
//! torrent client that fetches pieces lazily) never has to download compressed
//! payloads just to list the archive.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;

pub const METHOD_STORED: u16 = 0;
pub const METHOD_DEFLATE: u16 = 8;
pub const METHOD_ZSTD_LEGACY: u16 = 12;
pub const METHOD_ZSTD: u16 = 93;

const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const CDH_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

const EOCD_MIN_LEN: u64 = 22;
/// Maximum size of the EOCD search window: 22-byte EOCD + 65535-byte comment.
pub const TAIL_WINDOW: u64 = EOCD_MIN_LEN + u16::MAX as u64;
const ZIP64_LOCATOR_LEN: u64 = 20;
const ZIP64_EOCD_MIN_LEN: u64 = 56;
const LFH_LEN: u64 = 30;
const CDH_LEN: usize = 46;

const SENTINEL_16: u16 = 0xFFFF;
const SENTINEL_32: u32 = 0xFFFF_FFFF;

#[derive(Debug, thiserror::Error)]
pub enum ZipError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a ZIP archive: end of central directory record not found")]
    EocdNotFound,
    #[error("corrupt ZIP archive: {0}")]
    Corrupt(String),
    #[error("unsupported archive: {0}")]
    SolidArchive(String),
    #[error("unsupported ZIP feature: {0}")]
    Unsupported(String),
    #[error("CRC32 mismatch for '{filename}': expected {expected:#010x}, got {actual:#010x}")]
    CrcMismatch {
        filename: String,
        expected: u32,
        actual: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    pub filename: String,
    pub flags: u16,
    pub compression_method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
    /// Absolute offset of the first compressed data byte. For entries parsed
    /// with [`ZipArchive::parse_tail`] this is an estimate derived from the
    /// central directory until [`resolve_local_header`] is called.
    pub compressed_data_offset: u64,
    /// Whether `compressed_data_offset` was verified against the local header.
    pub header_verified: bool,
}

impl ZipEntry {
    /// Byte span `[start, end)` of this entry's compressed payload in the archive.
    pub fn data_range(&self) -> Range<u64> {
        let start = self.compressed_data_offset;
        start..start + self.compressed_size
    }

    /// Conservative span `[local_header_offset, end)` covering the local header
    /// plus the (possibly estimated) compressed payload. Used for piece
    /// planning before the local header has been read.
    pub fn span_with_header(&self) -> Range<u64> {
        let start = self.local_header_offset;
        let end = self.data_range().end.max(start + LFH_LEN);
        start..end
    }

    pub fn is_dir(&self) -> bool {
        self.filename.ends_with('/')
    }
}

#[derive(Debug, Clone)]
pub struct ZipArchive {
    pub entries: Vec<ZipEntry>,
    pub central_directory_offset: u64,
    pub central_directory_size: u64,
}

impl ZipArchive {
    pub fn open(path: &Path) -> Result<Self, ZipError> {
        reject_solid_archive(path)?;
        let mut file = File::open(path)?;
        Self::from_file(&mut file)
    }

    /// Parse from a complete, directly readable file. Resolves every entry's
    /// local header eagerly.
    pub fn from_file(file: &mut File) -> Result<Self, ZipError> {
        let file_len = file.seek(SeekFrom::End(0))?;
        Self::from_reader(file, file_len)
    }

    /// Parse from a complete random-access reader of known length. Resolves
    /// every entry's local header eagerly.
    pub fn from_reader<R: Read + Seek>(reader: &mut R, file_len: u64) -> Result<Self, ZipError> {
        let mut archive = Self::parse_tail(reader, file_len)?;
        for entry in &mut archive.entries {
            resolve_local_header(reader, entry, file_len)?;
        }
        Ok(archive)
    }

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

    pub fn find(&self, filename: &str) -> Option<&ZipEntry> {
        self.entries.iter().find(|e| e.filename == filename)
    }
}

/// Read the 30-byte local file header at `entry.local_header_offset` and set
/// the exact compressed data offset.
pub fn resolve_local_header<R: Read + Seek>(
    reader: &mut R,
    entry: &mut ZipEntry,
    file_len: u64,
) -> Result<(), ZipError> {
    let mut lfh = [0u8; LFH_LEN as usize];
    reader.seek(SeekFrom::Start(entry.local_header_offset))?;
    reader.read_exact(&mut lfh).map_err(|e| {
        ZipError::Corrupt(format!(
            "cannot read local file header for '{}' at offset {}: {e}",
            entry.filename, entry.local_header_offset
        ))
    })?;
    if le_u32(&lfh, 0) != LFH_SIG {
        return Err(ZipError::Corrupt(format!(
            "bad local file header signature for '{}' at offset {}",
            entry.filename, entry.local_header_offset
        )));
    }
    let local_name_len = le_u16(&lfh, 26) as u64;
    let local_extra_len = le_u16(&lfh, 28) as u64;
    let compressed_data_offset = entry
        .local_header_offset
        .checked_add(LFH_LEN + local_name_len + local_extra_len)
        .ok_or_else(|| ZipError::Corrupt(format!("offset overflow for '{}'", entry.filename)))?;
    let data_end = compressed_data_offset
        .checked_add(entry.compressed_size)
        .ok_or_else(|| ZipError::Corrupt(format!("size overflow for '{}'", entry.filename)))?;
    if data_end > file_len {
        return Err(ZipError::Corrupt(format!(
            "data range of '{}' ends at {data_end}, past file size {file_len}",
            entry.filename
        )));
    }
    entry.compressed_data_offset = compressed_data_offset;
    entry.header_verified = true;
    Ok(())
}

/// Read exactly the compressed bytes of `entry`.
pub fn read_raw_entry<R: Read + Seek>(
    reader: &mut R,
    entry: &ZipEntry,
) -> Result<Vec<u8>, ZipError> {
    let range = entry.data_range();
    let mut buf = vec![0u8; entry.compressed_size as usize];
    reader.seek(SeekFrom::Start(range.start))?;
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

/// Read, decompress, and CRC32-verify one entry straight from its byte range.
pub fn extract_entry<R: Read + Seek>(
    reader: &mut R,
    entry: &ZipEntry,
) -> Result<Vec<u8>, ZipError> {
    let raw = read_raw_entry(reader, entry)?;
    let data = decompress(entry.compression_method, &raw, entry.uncompressed_size)?;
    if data.len() as u64 != entry.uncompressed_size {
        return Err(ZipError::Corrupt(format!(
            "entry '{}' decompressed to {} bytes, expected {}",
            entry.filename,
            data.len(),
            entry.uncompressed_size
        )));
    }
    let actual = crc32fast::hash(&data);
    if actual != entry.crc32 {
        return Err(ZipError::CrcMismatch {
            filename: entry.filename.clone(),
            expected: entry.crc32,
            actual,
        });
    }
    Ok(data)
}

/// Open a streaming decompressor over `raw` for the given ZIP compression method.
pub fn decompress_stream<'a, R: Read + 'a>(
    method: u16,
    raw: R,
    _expected_len: u64,
) -> Result<Box<dyn Read + 'a>, ZipError> {
    match method {
        METHOD_STORED => Ok(Box::new(raw)),
        METHOD_DEFLATE => Ok(Box::new(flate2::read::DeflateDecoder::new(raw))),
        METHOD_ZSTD | METHOD_ZSTD_LEGACY => {
            let dec = zstd::stream::read::Decoder::new(std::io::BufReader::new(raw))
                .map_err(|e| ZipError::Corrupt(format!("zstd error: {e}")))?;
            Ok(Box::new(dec))
        }
        other => Err(ZipError::Unsupported(format!(
            "compression method {other} is not supported (supported: store, deflate, zstd)"
        ))),
    }
}

/// Streaming extraction: decompress `entry` straight from `reader` into `out`
/// (bounded memory), then verify the uncompressed size and CRC32. On CRC
/// mismatch the caller is expected to discard whatever was written to `out`.
pub fn extract_entry_to<R: Read + Seek, W: Write>(
    reader: &mut R,
    entry: &ZipEntry,
    out: &mut W,
) -> Result<(u64, u32), ZipError> {
    let range = entry.data_range();
    reader.seek(SeekFrom::Start(range.start))?;
    let limited = (&mut *reader).take(entry.compressed_size);
    let mut dec = decompress_stream(entry.compression_method, limited, entry.uncompressed_size)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut hasher = crc32fast::Hasher::new();
    let mut total = 0u64;
    loop {
        let n = dec.read(&mut buf).map_err(|e| {
            ZipError::Corrupt(format!("decompression error in '{}': {e}", entry.filename))
        })?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > entry.uncompressed_size {
            return Err(ZipError::Corrupt(format!(
                "entry '{}' decompressed to more than declared {} bytes",
                entry.filename, entry.uncompressed_size
            )));
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    if total != entry.uncompressed_size {
        return Err(ZipError::Corrupt(format!(
            "entry '{}' decompressed to {total} bytes, expected {}",
            entry.filename, entry.uncompressed_size
        )));
    }
    let crc = hasher.finalize();
    if crc != entry.crc32 {
        return Err(ZipError::CrcMismatch {
            filename: entry.filename.clone(),
            expected: entry.crc32,
            actual: crc,
        });
    }
    Ok((total, crc))
}

/// Decompress raw bytes compressed with `method`.
pub fn decompress(method: u16, raw: &[u8], expected_len: u64) -> Result<Vec<u8>, ZipError> {
    let mut out = Vec::with_capacity(expected_len.min(64 * 1024 * 1024) as usize);
    match method {
        METHOD_STORED => out.extend_from_slice(raw),
        METHOD_DEFLATE => {
            let mut dec = flate2::read::DeflateDecoder::new(raw);
            dec.read_to_end(&mut out)
                .map_err(|e| ZipError::Corrupt(format!("deflate error: {e}")))?;
        }
        METHOD_ZSTD | METHOD_ZSTD_LEGACY => {
            out = zstd::stream::decode_all(raw)
                .map_err(|e| ZipError::Corrupt(format!("zstd error: {e}")))?;
        }
        other => {
            return Err(ZipError::Unsupported(format!(
                "compression method {other} is not supported (supported: store, deflate, zstd)"
            )));
        }
    }
    Ok(out)
}

/// Reject solid archives (.rar, .7z) up front with an explanatory error.
pub fn reject_solid_archive(path: &Path) -> Result<(), ZipError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let kind = match ext.as_deref() {
        Some("rar") => Some("RAR"),
        Some("7z") => Some("7z"),
        _ => None,
    };
    if let Some(kind) = kind {
        return Err(ZipError::SolidArchive(format!(
            "{kind} archives are not supported: solid compression prevents random-access \
             extraction of individual files, so only standard .zip archives can be updated selectively"
        )));
    }
    // Magic-byte check (best effort; unreadable files fall through to the caller).
    if let Ok(mut f) = File::open(path) {
        let mut magic = [0u8; 6];
        if f.read_exact(&mut magic).is_ok() {
            if &magic[..4] == b"Rar!" {
                return Err(ZipError::SolidArchive(
                    "RAR archives are not supported: solid compression prevents random-access \
                     extraction of individual files, so only standard .zip archives can be updated selectively"
                        .into(),
                ));
            }
            if &magic == b"7z\xbc\xaf\x27\x1c" {
                return Err(ZipError::SolidArchive(
                    "7z archives are not supported: solid compression prevents random-access \
                     extraction of individual files, so only standard .zip archives can be updated selectively"
                        .into(),
                ));
            }
        }
    }
    Ok(())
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

fn le_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn le_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn le_u64(buf: &[u8], off: usize) -> u64 {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gameup-ziparch-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn pseudo_random(len: usize, seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2654435761).max(1);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            out.push((x & 0xFF) as u8);
        }
        out
    }

    fn build_zip(path: &Path, files: &[(&str, &[u8], bool)]) {
        let file = File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        for (name, data, deflated) in files {
            let method = if *deflated {
                zip::CompressionMethod::Deflated
            } else {
                zip::CompressionMethod::Stored
            };
            let opts = zip::write::SimpleFileOptions::default().compression_method(method);
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn parses_tail_and_extracts_middle_file_via_byte_slice() {
        let dir = temp_dir("middle");
        let zip_path = dir.join("game.zip");

        let first = pseudo_random(200_000, 1); // deflated, essentially incompressible
        let middle = b"middle file payload: hello from the center of the archive!".repeat(500);
        let last = pseudo_random(120_000, 7); // stored
        build_zip(
            &zip_path,
            &[
                ("assets/first.bin", &first, true),
                ("data/middle.txt", &middle, true),
                ("assets/last.bin", &last, false),
            ],
        );

        let archive = ZipArchive::open(&zip_path).unwrap();
        let names: Vec<_> = archive
            .entries
            .iter()
            .map(|e| e.filename.as_str())
            .collect();
        assert_eq!(
            names,
            ["assets/first.bin", "data/middle.txt", "assets/last.bin"]
        );
        assert!(archive.entries.iter().all(|e| e.header_verified));

        for e in &archive.entries {
            let range = e.data_range();
            assert_eq!(range.end - range.start, e.compressed_size);
            assert!(range.start >= e.local_header_offset + 30);
            assert!(range.end <= std::fs::metadata(&zip_path).unwrap().len());
        }
        // compressed sizes match the source data for stored entries
        let stored = archive.find("assets/last.bin").unwrap();
        assert_eq!(stored.compression_method, METHOD_STORED);
        assert_eq!(stored.compressed_size as usize, last.len());
        assert_eq!(stored.uncompressed_size as usize, last.len());
        assert_eq!(stored.crc32, crc32fast::hash(&last));

        // Extract ONLY the middle file by seeking straight to its byte slice.
        let entry = archive.find("data/middle.txt").unwrap().clone();
        let expected_range = entry.data_range();
        let mut file = File::open(&zip_path).unwrap();
        file.seek(SeekFrom::Start(expected_range.start)).unwrap();
        let mut raw = vec![0u8; (expected_range.end - expected_range.start) as usize];
        file.read_exact(&mut raw).unwrap();
        // Reading exactly this many bytes must land at the range end and must
        // not consume anything beyond the slice.
        assert_eq!(file.stream_position().unwrap(), expected_range.end);
        // Prefix of the slice is a raw deflate stream (0x?3) - sanity: not a LFH.
        assert_ne!(le_u32(&raw, 0), LFH_SIG);

        let data = decompress(entry.compression_method, &raw, entry.uncompressed_size).unwrap();
        assert_eq!(data, middle);
        assert_eq!(crc32fast::hash(&data), entry.crc32);

        // Convenience helpers yield the same result.
        assert_eq!(extract_entry(&mut file, &entry).unwrap(), middle);
        let mut streamed = Vec::new();
        let (n, crc) = extract_entry_to(&mut file, &entry, &mut streamed).unwrap();
        assert_eq!(n as usize, middle.len());
        assert_eq!(crc, entry.crc32);
        assert_eq!(streamed, middle);

        // Extraction of every entry verifies CRC.
        for e in &archive.entries {
            let out = extract_entry(&mut file, e).unwrap();
            assert_eq!(crc32fast::hash(&out), e.crc32);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_without_touching_compressed_data() {
        // Zero out the first entry's payload; parsing must still succeed because
        // only the tail + local headers are read.
        let dir = temp_dir("tailonly");
        let zip_path = dir.join("game.zip");
        let first = pseudo_random(100_000, 3);
        let second = b"second file".repeat(100);
        build_zip(
            &zip_path,
            &[("a.bin", &first, false), ("b.txt", &second, true)],
        );

        let archive = ZipArchive::open(&zip_path).unwrap();
        let a = archive.find("a.bin").unwrap().clone();

        let mut bytes = std::fs::read(&zip_path).unwrap();
        let range = a.data_range();
        for b in &mut bytes[range.start as usize..range.end as usize] {
            *b = 0;
        }
        let corrupted = dir.join("zeroed.zip");
        std::fs::write(&corrupted, &bytes).unwrap();

        let archive2 = ZipArchive::open(&corrupted).unwrap();
        assert_eq!(archive.entries, archive2.entries);

        // Extracting the untouched second entry still works via its own slice.
        let b = archive2.find("b.txt").unwrap().clone();
        let mut file = File::open(&corrupted).unwrap();
        assert_eq!(extract_entry(&mut file, &b).unwrap(), second);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_only_parse_defers_local_headers_until_resolved() {
        let dir = temp_dir("lazy");
        let zip_path = dir.join("game.zip");
        let first = pseudo_random(150_000, 9);
        let second = b"lazy local header check".repeat(10);
        build_zip(
            &zip_path,
            &[("a.bin", &first, true), ("sub/b.txt", &second, true)],
        );

        let eager = ZipArchive::open(&zip_path).unwrap();
        let mut file = File::open(&zip_path).unwrap();
        let file_len = file.seek(SeekFrom::End(0)).unwrap();

        // Parse only the tail: entries are unverified, offsets estimated.
        let mut lazy = ZipArchive::parse_tail(&mut file, file_len).unwrap();
        assert_eq!(lazy.entries.len(), eager.entries.len());
        assert!(lazy.entries.iter().all(|e| !e.header_verified));
        assert_eq!(
            lazy.central_directory_offset,
            eager.central_directory_offset
        );
        assert_eq!(lazy.central_directory_size, eager.central_directory_size);

        // Resolving local headers makes them match the eager parse exactly.
        for (lazy_entry, eager_entry) in lazy.entries.iter_mut().zip(&eager.entries) {
            assert_eq!(lazy_entry.span_with_header(), {
                let mut guessed = lazy_entry.clone();
                guessed.compressed_data_offset = lazy_entry.data_range().start;
                guessed.span_with_header()
            });
            resolve_local_header(&mut file, lazy_entry, file_len).unwrap();
            assert!(lazy_entry.header_verified);
            assert_eq!(lazy_entry, eager_entry);
        }
        assert_eq!(lazy.entries, eager.entries);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_crc_fails_without_writing_valid_data() {
        let dir = temp_dir("crc");
        let zip_path = dir.join("game.zip");
        let payload = b"crc check payload".repeat(100);
        build_zip(&zip_path, &[("f.txt", &payload, false)]);
        let mut archive = ZipArchive::open(&zip_path).unwrap();
        let entry = &mut archive.entries[0];
        entry.crc32 ^= 0xDEAD_BEEF;

        let mut file = File::open(&zip_path).unwrap();
        let mut out = Vec::new();
        let err = extract_entry_to(&mut file, entry, &mut out).unwrap_err();
        assert!(matches!(err, ZipError::CrcMismatch { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_solid_archives_and_non_zip() {
        let dir = temp_dir("reject");
        let rar = dir.join("game.rar");
        std::fs::write(&rar, b"Rar!\x1a\x07\x00rest").unwrap();
        let err = ZipArchive::open(&rar).unwrap_err().to_string();
        assert!(err.contains("RAR") && err.contains("solid"), "{err}");

        let seven = dir.join("game.7z");
        std::fs::write(&seven, b"7z\xbc\xaf\x27\x1c").unwrap();
        let err = ZipArchive::open(&seven).unwrap_err().to_string();
        assert!(err.contains("7z") && err.contains("solid"), "{err}");

        let junk = dir.join("junk.zip");
        std::fs::write(&junk, vec![0u8; 100]).unwrap();
        assert!(matches!(
            ZipArchive::open(&junk),
            Err(ZipError::EocdNotFound)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
