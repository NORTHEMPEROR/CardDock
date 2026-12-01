use std::fs::File;
use std::hash::Hasher as StdHasher;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};
use twox_hash::XxHash64;

use crate::models::HashAlgorithm;

/// 4 MiB sequential I/O buffer for high-throughput SSD/CFexpress/SD transfers.
pub const IO_BUFFER_SIZE: usize = 4 * 1024 * 1024;

pub enum StreamingHasher {
    Blake3(Box<blake3::Hasher>),
    XxHash64(XxHash64),
    Sha256(Sha256),
}

impl StreamingHasher {
    pub fn new(algorithm: HashAlgorithm) -> Self {
        match algorithm {
            HashAlgorithm::Blake3 => Self::Blake3(Box::new(blake3::Hasher::new())),
            HashAlgorithm::XxHash64 => Self::XxHash64(XxHash64::with_seed(0)),
            HashAlgorithm::Sha256 => Self::Sha256(Sha256::new()),
        }
    }

    #[inline]
    pub fn update(&mut self, data: &[u8]) {
        match self {
            Self::Blake3(h) => {
                h.update(data);
            }
            Self::XxHash64(h) => {
                h.write(data);
            }
            Self::Sha256(h) => {
                h.update(data);
            }
        }
    }

    pub fn finalize(self) -> String {
        match self {
            Self::Blake3(h) => h.finalize().to_hex().to_string(),
            Self::XxHash64(h) => format!("{:016x}", h.finish()),
            Self::Sha256(h) => hex::encode(h.finalize()),
        }
    }
}

/// Re-opens and reads a file sequentially from disk to compute its hash.
/// Supports cancellation and optional per-chunk byte progress callbacks.
pub fn hash_file_from_disk<F>(
    path: &Path,
    algorithm: HashAlgorithm,
    cancel_flag: &AtomicBool,
    mut on_chunk: F,
) -> Result<Option<String>, io::Error>
where
    F: FnMut(u64),
{
    let mut file = File::open(path)?;
    let mut hasher = StreamingHasher::new(algorithm);
    let mut buf = vec![0u8; IO_BUFFER_SIZE];

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            return Ok(None);
        }

        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        on_chunk(n as u64);
    }

    Ok(Some(hasher.finalize()))
}
