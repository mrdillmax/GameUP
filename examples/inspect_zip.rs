use gameup::ziparch::{ZipArchive, extract_entry};
use std::collections::BTreeMap;
use std::fs::File;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: inspect_zip <path.zip>");
    let t = std::time::Instant::now();
    let archive = ZipArchive::open(std::path::Path::new(&path))?;
    println!(
        "parsed {} entries in {:?}; central dir at {} ({} bytes)",
        archive.entries.len(),
        t.elapsed(),
        archive.central_directory_offset,
        archive.central_directory_size
    );
    let mut by_method = BTreeMap::new();
    let mut total_uncomp = 0u64;
    let mut total_comp = 0u64;
    for e in &archive.entries {
        *by_method.entry(e.compression_method).or_insert(0usize) += 1;
        total_uncomp += e.uncompressed_size;
        total_comp += e.compressed_size;
    }
    println!("methods: {by_method:?}");
    println!("total uncompressed: {total_uncomp}, compressed payload: {total_comp}");
    for e in archive.entries.iter().take(5) {
        println!(
            "  {} method={} comp={} uncomp={} range={:?}",
            e.filename,
            e.compression_method,
            e.compressed_size,
            e.uncompressed_size,
            e.data_range()
        );
    }
    let mut candidates: Vec<_> = archive
        .entries
        .iter()
        .filter(|e| {
            !e.is_dir() && e.uncompressed_size > 0 && e.uncompressed_size <= 4 * 1024 * 1024
        })
        .collect();
    candidates.sort_by_key(|e| e.compressed_size);
    if let Some(e) = candidates.first() {
        let mut file = File::open(&path)?;
        let data = extract_entry(&mut file, e)?;
        println!(
            "extracted+CRC-verified smallest sample '{}' ({} bytes)",
            e.filename,
            data.len()
        );
    }
    Ok(())
}
