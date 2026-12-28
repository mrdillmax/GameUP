//! Local header resolution, decompression, and verified extraction.

use super::parser::{le_u16, le_u32};
use super::*;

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
