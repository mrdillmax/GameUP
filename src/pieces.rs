//! Step 3: Piece-Range Calculator.
//!
//! Pure conversion of compressed byte spans into deduplicated, sorted torrent
//! piece indices.

use std::collections::BTreeSet;
use std::ops::Range;

/// Map absolute byte ranges `[start, end)` to the inclusive set of torrent
/// pieces that intersect them.
///
/// * Empty ranges are ignored.
/// * Pieces at or beyond `total_pieces` are clamped away (a range that extends
///   past the torrent's end only selects the pieces that actually exist).
/// * `piece_length == 0` or `total_pieces == 0` yields an empty result.
/// * Result is deduplicated and sorted ascending.
pub fn map_ranges_to_pieces(
    byte_ranges: &[Range<u64>],
    piece_length: u64,
    total_pieces: usize,
) -> Vec<usize> {
    if piece_length == 0 || total_pieces == 0 {
        return Vec::new();
    }
    let mut pieces = BTreeSet::new();
    let max_piece = total_pieces - 1;
    for range in byte_ranges {
        if range.start >= range.end {
            continue;
        }
        let first = range.start / piece_length;
        let last = (range.end - 1) / piece_length;
        if first > max_piece as u64 {
            continue;
        }
        let last = last.min(max_piece as u64);
        for p in first..=last {
            pieces.insert(p as usize);
        }
    }
    pieces.into_iter().collect()
}

/// Convenience wrapper around [`map_ranges_to_pieces`] for a single entry range.
pub fn map_range_to_pieces(
    range: Range<u64>,
    piece_length: u64,
    total_pieces: usize,
) -> Vec<usize> {
    map_ranges_to_pieces(std::slice::from_ref(&range), piece_length, total_pieces)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_spanning_two_pieces_selects_both() {
        // piece_length 100, range 90..210 crosses pieces 0, 1, 2
        assert_eq!(map_range_to_pieces(90..210, 100, 10), vec![0, 1, 2]);
        // range 90..200 touches only 0 and 1 (end is exclusive)
        assert_eq!(map_range_to_pieces(90..200, 100, 10), vec![0, 1]);
        // range fully inside one piece
        assert_eq!(map_range_to_pieces(10..90, 100, 10), vec![0]);
        // aligned range: [100, 200) does not touch piece 0 or 2
        assert_eq!(map_range_to_pieces(100..200, 100, 10), vec![1]);
    }

    #[test]
    fn two_small_entries_sharing_one_piece_deduplicate() {
        let ranges = [10..20, 30..40, 95..105];
        assert_eq!(map_ranges_to_pieces(&ranges, 100, 10), vec![0, 1]);
        let same = [10..20, 20..30, 50..60];
        assert_eq!(map_ranges_to_pieces(&same, 100, 10), vec![0]);
    }

    #[test]
    fn tail_eocd_offset_maps_to_final_pieces() {
        // 10 MiB archive, 4 MiB pieces => pieces 0,1,2 (last piece partial)
        let file_len: u64 = 10 * 1024 * 1024;
        let piece_len: u64 = 4 * 1024 * 1024;
        let total_pieces = 3;
        // last 64 KiB of the archive
        let tail = (file_len - 64 * 1024)..file_len;
        assert_eq!(map_range_to_pieces(tail, piece_len, total_pieces), vec![2]);
        // central directory starts 40000 bytes before EOF (still final piece)
        let cd = (file_len - 40_000)..file_len;
        assert_eq!(map_range_to_pieces(cd, piece_len, total_pieces), vec![2]);
        // oversized central directory spanning backwards into pieces 1 and 2
        let big_cd = (file_len - 5 * 1024 * 1024)..file_len;
        assert_eq!(
            map_range_to_pieces(big_cd, piece_len, total_pieces),
            vec![1, 2]
        );
    }

    #[test]
    fn ignores_empty_ranges_and_clamps_past_end() {
        assert_eq!(map_ranges_to_pieces(&[], 100, 10), Vec::<usize>::new());
        // A slice with a single empty range contributes no pieces.
        let empty = 50u64..50;
        assert_eq!(map_ranges_to_pieces(&[empty], 100, 10), Vec::<usize>::new());
        assert_eq!(map_range_to_pieces(0..10, 0, 10), Vec::<usize>::new());
        assert_eq!(map_range_to_pieces(0..10, 100, 0), Vec::<usize>::new());
        // only 3 pieces exist even though range extends to 1000
        assert_eq!(map_range_to_pieces(250..1000, 100, 3), vec![2]);
        // entirely past end
        assert_eq!(map_range_to_pieces(500..600, 100, 3), Vec::<usize>::new());
    }
}
