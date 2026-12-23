//! Pinned model contents. The cache is process-local and invalidated by file
//! replacement, modification or a change in the expected digest. New downloads
//! are always hashed in full before the final filename becomes visible.
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    hash: &'static str,
}

// Several windows ask for the model list at startup. Share the in-flight
// check for a given file while allowing other files to verify independently.
type Check = Arc<Mutex<Option<(Stamp, bool)>>>;
static CACHE: LazyLock<Mutex<HashMap<PathBuf, Check>>> = LazyLock::new(Default::default);

impl Pin {
    fn stamp(&self, path: &Path) -> Option<Stamp> {
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() != self.bytes {
            return None;
        }
        Some(Stamp {
            size: meta.len(),
            modified: meta.modified().ok()?,
            created: meta.created().ok(),
            hash: self.sha256,
        })
    }

    pub fn matches(&self, path: &Path) -> bool {
        let check = {
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= 256 && !cache.contains_key(path) {
                cache.clear();
            }
            cache.entry(path.to_owned()).or_default().clone()
        };
        let mut cached = check.lock().unwrap_or_else(|e| e.into_inner());
        let Some(before) = self.stamp(path) else {
            *cached = None;
            return false;
        };
        if let Some((stamp, valid)) = &*cached
            && stamp == &before
        {
            return *valid;
        }
        let Ok(valid) = self.hash_matches(path) else {
            return false;
        };
        if self.stamp(path).as_ref() != Some(&before) {
            return false;
        }
        *cached = Some((before, valid));
        valid
    }

    pub fn invalidate(&self, path: &Path) {
        if let Ok(mut cache) = CACHE.lock() {
            cache.remove(path);
        }
    }

    pub fn hash_matches(&self, path: &Path) -> io::Result<bool> {
        let mut file = File::open(path)?;
        if file.metadata()?.len() != self.bytes {
            return Ok(false);
        }
        let mut buffer = vec![0_u8; 256 * 1024];
        let mut hasher = Sha256::new();
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
        }
        Ok(format!("{:x}", hasher.finalize()) == self.sha256)
    }
}

pub const SILERO: Pin = Pin {
    name: "ggml-silero-v5.1.2.bin",
    bytes: 885_098,
    sha256: "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_cache_entry_expires_on_same_size_damage_and_truncation() {
        let pin = Pin {
            name: "abc",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let path = std::env::temp_dir().join(format!("rustcluely-pin-{}", std::process::id()));
        fs::write(&path, b"abc").unwrap();
        assert!(pin.matches(&path));
        assert!(pin.matches(&path));
        fs::write(&path, b"abd").unwrap();
        // Use an explicit timestamp to also exercise low-resolution filesystems.
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();
        assert!(!pin.matches(&path));
        fs::write(&path, b"ab").unwrap();
        assert!(!pin.matches(&path));
        fs::remove_file(path).unwrap();
    }
}
