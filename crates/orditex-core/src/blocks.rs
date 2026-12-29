//! Shared low-level block primitives for Orditex storage.
//!
//! Two workloads share these primitives but not their policy:
//! * immutable history blocks (`orditex-store::ContentStore`): content-defined splitting
//!   ([`split_blocks`]), SHA-256 addressed objects, LZ4 compressed with length+SHA verification;
//! * mutable large-file spill chunks (`orditex_core::buffer_chunk::ChunkBuffer`): fixed 1 MiB
//!   line-boundary blocks that are rewritten in place by edits, stored with [`pack_verified`]
//!   so crash-recovery files are compact and checked for corruption. They never enter CAS.
use sha2::{Digest, Sha256};

/// Minimum historical block size (bytes before the first content-defined anchor may cut).
pub const BLOCK_MIN: usize = 4096;
/// Hard upper bound for one historical block / mutable spill chunk target.
pub const BLOCK_MAX: usize = 16384;
/// Anchor mask: one boundary per ~32 lines on average when a line hash hits zero bits.
pub const BOUNDARY_MASK: u64 = 0x1f;

/// Raw SHA-256 digest.
pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().into()
}

/// Lower-case SHA-256 hex digest.
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256_bytes(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Compress one immutable block with an LZ4 size header. The size header is only a fast path:
/// history readers still verify length and SHA-256 against the manifest reference.
pub fn pack_block(raw: &[u8]) -> Vec<u8> {
    lz4_flex::compress_prepend_size(raw)
}

/// Inverse of [`pack_block`]; returns decompressed bytes without integrity judgement.
pub fn unpack_block(packed: &[u8]) -> std::result::Result<Vec<u8>, String> {
    lz4_flex::decompress_size_prepended(packed).map_err(|e| e.to_string())
}

const VERIFIED_MAGIC: &[u8; 4] = b"ODX1";
const VERIFIED_HEADER: usize = 4 + 32;

/// Pack a mutable spill chunk with magic + SHA-256 + LZ4. Used for `.chunk` recovery files:
/// compact on disk, and a truncated or externally corrupted file is rejected on read instead
/// of being merged silently into the user's document.
pub fn pack_verified(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(VERIFIED_HEADER + raw.len() / 2 + 16);
    out.extend_from_slice(VERIFIED_MAGIC);
    out.extend_from_slice(&sha256_bytes(raw));
    out.extend_from_slice(&pack_block(raw));
    out
}

/// Inverse of [`pack_verified`]. Files without the magic header are legacy raw UTF-8 spill
/// chunks written by earlier builds; they are returned unchanged so crash recovery keeps working.
pub fn unpack_verified(packed: &[u8]) -> std::result::Result<Vec<u8>, String> {
    if !packed.starts_with(VERIFIED_MAGIC) {
        // Legacy files were plain UTF-8 text. Binary garbage with a damaged magic is rejected.
        if std::str::from_utf8(packed).is_ok() {
            return Ok(packed.to_vec());
        }
        return Err("spill chunk has an unknown format or damaged header".into());
    }
    if packed.len() < VERIFIED_HEADER + 4 {
        return Err("spill chunk is truncated".into());
    }
    let digest = &packed[4..36];
    let raw = unpack_block(&packed[36..])?;
    if sha256_bytes(&raw).as_slice() != digest {
        return Err("spill chunk checksum mismatch".into());
    }
    Ok(raw)
}

/// Split raw bytes at line-ended content-defined boundaries for immutable history storage.
///
/// The rolling hash is reset at every boundary, including the hard `BLOCK_MAX` cut in the
/// middle of an over-long line. Resetting on hard cuts matters: otherwise the next line's hash
/// still depends on the previous block and insertion resynchronisation is lost until the next
/// newline. Hashing each whole line means inserting a sentence does not move boundaries after
/// the next anchor, unlike reset-per-chunk CDC.
pub fn split_blocks(data: &[u8]) -> Vec<&[u8]> {
    if data.is_empty() {
        return vec![];
    }
    const SEED: u64 = 0xcbf29ce484222325;
    let (mut out, mut start, mut lh) = (Vec::new(), 0usize, SEED);
    for (i, &b) in data.iter().enumerate() {
        lh ^= b as u64;
        lh = lh.wrapping_mul(0x100000001b3);
        let len = i + 1 - start;
        if len >= BLOCK_MAX {
            out.push(&data[start..=i]);
            start = i + 1;
            lh = SEED;
        } else if b == b'\n' {
            let boundary = len >= BLOCK_MIN && (lh & BOUNDARY_MASK) == 0;
            lh = SEED;
            if boundary {
                out.push(&data[start..=i]);
                start = i + 1;
            }
        }
    }
    if start < data.len() {
        out.push(&data[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(seed: &str) -> String {
        (0..700)
            .map(|i| {
                format!(
                    "{seed}第{i}段。春天来了，这是一段用于块边界测试的中文正文，{}。\n",
                    "花".repeat(i % 13 + 1)
                )
            })
            .collect()
    }

    #[test]
    fn history_blocks_reassemble_respect_bounds_and_dedup_a_local_edit() {
        let a = sample("").into_bytes();
        let blocks = split_blocks(&a);
        assert!(blocks.len() > 3);
        assert_eq!(blocks.concat(), a);
        for (i, b) in blocks.iter().enumerate() {
            assert!(b.len() <= BLOCK_MAX);
            if i + 1 < blocks.len() {
                assert!(
                    b.last() == Some(&b'\n') || b.len() == BLOCK_MAX,
                    "block {i} ended at a non-boundary"
                );
            }
        }
        let ha: std::collections::HashSet<_> = blocks.iter().map(|b| sha256_hex(b)).collect();
        let mut b = a.clone();
        let needle = "第350段。".as_bytes();
        let at = a.windows(needle.len()).position(|w| w == needle).unwrap();
        let inserted = "第350段（新插入一句）。".as_bytes();
        b.splice(at..at + needle.len(), inserted.iter().copied());
        let fresh = split_blocks(&b)
            .into_iter()
            .filter(|blk| !ha.contains(&sha256_hex(blk)))
            .count();
        assert!(
            fresh <= 3,
            "one local edit should add only a few new blocks, got {fresh}"
        );
    }

    #[test]
    fn hard_cut_resets_hash_state_and_resyncs() {
        let huge_a = "甲".repeat(BLOCK_MAX * 2 + 123);
        let huge_b = format!("乙{}", "甲".repeat(BLOCK_MAX * 2 + 122));
        let tail = sample("尾");
        let a = format!("{huge_a}\n{tail}");
        let b = format!("{huge_b}\n{tail}");
        let ha: std::collections::HashSet<_> = split_blocks(a.as_bytes())
            .into_iter()
            .map(sha256_hex)
            .collect();
        let hb: Vec<_> = split_blocks(b.as_bytes())
            .into_iter()
            .map(sha256_hex)
            .collect();
        let shared_tail = split_blocks(tail.as_bytes()).len();
        let reused = hb.iter().filter(|h| ha.contains(*h)).count();
        assert!(
            reused + 1 >= shared_tail,
            "hash state leaked past a hard cut: reused {reused}, tail blocks {shared_tail}"
        );
    }

    #[test]
    fn verified_chunks_roundtrip_detect_corruption_and_accept_legacy_raw() {
        let raw = sample("压缩").into_bytes();
        let packed = pack_verified(&raw);
        assert!(packed.starts_with(VERIFIED_MAGIC));
        assert!(
            packed.len() < raw.len(),
            "repetitive text should compress: {} -> {}",
            raw.len(),
            packed.len()
        );
        assert_eq!(unpack_verified(&packed).unwrap(), raw);
        for idx in [4usize, 20, 35, packed.len() - 1] {
            let mut bad = packed.clone();
            bad[idx] ^= 0x40;
            assert!(
                unpack_verified(&bad).is_err(),
                "flipped byte {idx} must be rejected"
            );
        }
        // Legacy raw spill chunks (earlier builds wrote plain UTF-8) remain readable.
        assert_eq!(
            unpack_verified(b"dirty legacy raw\n").unwrap(),
            b"dirty legacy raw\n"
        );
    }
}
