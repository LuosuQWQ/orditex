//! Unified immutable content store for derived/history data.
//!
//! Mutable large-file edit chunks (`ChunkBuffer`) stay separate, but they reuse the same
//! split/compress/hash primitives exposed from this module. History blocks are never mutated:
//! project versions are logical manifests that reference these content-addressed blobs.
use crate::{atomic::write_atomic, util::ensure_dir};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

type Result<T> = orditex_core::Result<T>;

// Block splitting / hashing / compression primitives live in orditex-core so the mutable
// large-file ChunkBuffer and this immutable history CAS share one implementation.
pub use orditex_core::blocks::{
    BLOCK_MAX, BLOCK_MIN, BOUNDARY_MASK, pack_block, sha256_hex, split_blocks, unpack_block,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlobRef {
    pub hash: String,
    pub raw_len: u64,
}

#[derive(Debug, Clone)]
pub struct ContentStore {
    dir: PathBuf,
}

impl ContentStore {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self {
            dir: project_root.as_ref().join(".orditex/history/objects"),
        }
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    fn path(&self, hash: &str) -> PathBuf {
        let safe = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        if !safe {
            return self.dir.join("invalid");
        };
        self.dir.join(&hash[..2]).join(hash)
    }
    /// Store data as content-addressed blocks. Existing objects are never rewritten.
    pub fn put(&self, data: &[u8]) -> Result<Vec<BlobRef>> {
        let mut refs = Vec::new();
        for raw in split_blocks(data) {
            let hash = sha256_hex(raw);
            let p = self.path(&hash);
            if !p.exists() {
                ensure_dir(p.parent().unwrap())?;
                write_atomic(&p, &pack_block(raw))?;
            }
            refs.push(BlobRef {
                hash,
                raw_len: raw.len() as u64,
            });
        }
        Ok(refs)
    }
    /// Read one block and verify both declared length and SHA-256 before returning bytes.
    pub fn get(&self, r: &BlobRef) -> Result<Vec<u8>> {
        let p = self.path(&r.hash);
        let packed = std::fs::read(&p).map_err(|e| {
            orditex_core::OrditexError::general(format!("content block {}: {e}", p.display()))
        })?;
        let raw = unpack_block(&packed).map_err(|e| {
            orditex_core::OrditexError::general(format!("content block {}: {e}", r.hash))
        })?;
        if raw.len() as u64 != r.raw_len || sha256_hex(&raw) != r.hash {
            return Err(orditex_core::OrditexError::general(format!(
                "content block {} integrity check failed",
                r.hash
            )));
        }
        Ok(raw)
    }
    pub fn read_joined(&self, refs: &[BlobRef]) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(refs.iter().map(|r| r.raw_len as usize).sum());
        for r in refs {
            out.extend_from_slice(&self.get(r)?);
        }
        Ok(out)
    }
    pub fn object_bytes(&self, used: &HashSet<String>) -> u64 {
        used.iter()
            .filter_map(|h| std::fs::metadata(self.path(h)).ok())
            .map(|m| m.len())
            .sum()
    }
    /// Delete object files not referenced by any retained version. Empty fan-out dirs are removed.
    pub fn gc(&self, used: &HashSet<String>) -> Result<(usize, u64)> {
        let (mut removed, mut freed) = (0usize, 0u64);
        if !self.dir.is_dir() {
            return Ok((removed, freed));
        }
        let entries = std::fs::read_dir(&self.dir)
            .map_err(|e| orditex_core::OrditexError::general(format!("content gc: {e}")))?;
        for entry in entries {
            let Ok(entry) = entry else { continue };
            if !entry.path().is_dir() {
                continue;
            }
            let Ok(objects) = std::fs::read_dir(entry.path()) else {
                continue;
            };
            for obj in objects.flatten() {
                let name = obj.file_name().to_string_lossy().to_string();
                if !used.contains(&name) {
                    let n = obj.metadata().map(|m| m.len()).unwrap_or(0);
                    if std::fs::remove_file(obj.path()).is_ok() {
                        removed += 1;
                        freed += n;
                    }
                }
            }
            // Only removes the directory when it is empty; a concurrent writer keeps its fan-out.
            let _ = std::fs::remove_dir(entry.path());
        }
        Ok((removed, freed))
    }
}
