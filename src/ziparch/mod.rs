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

    pub fn find(&self, filename: &str) -> Option<&ZipEntry> {
        self.entries.iter().find(|e| e.filename == filename)
    }
}

mod extract;
mod parser;

pub use self::extract::{
    decompress, decompress_stream, extract_entry, extract_entry_to, read_raw_entry,
    reject_solid_archive, resolve_local_header,
};
#[cfg(test)]
use self::parser::le_u32;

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
