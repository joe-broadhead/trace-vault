use crate::error::{DomainError, DomainResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Content-addressed digest. Default algorithm is SHA-256; BLAKE3 is available.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ContentHash {
    pub algo: HashAlgo,
    pub hex: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HashAlgo {
    Sha256,
    Blake3,
}

impl ContentHash {
    pub fn sha256_bytes(bytes: &[u8]) -> Self {
        let mut h = Sha256::new();
        h.update(bytes);
        let dig = h.finalize();
        Self {
            algo: HashAlgo::Sha256,
            hex: hex::encode(dig),
        }
    }

    pub fn blake3_bytes(bytes: &[u8]) -> Self {
        let dig = blake3::hash(bytes);
        Self {
            algo: HashAlgo::Blake3,
            hex: dig.to_hex().to_string(),
        }
    }

    pub fn parse(algo: HashAlgo, hex_str: &str) -> DomainResult<Self> {
        let expected = match algo {
            HashAlgo::Sha256 => 64,
            HashAlgo::Blake3 => 64,
        };
        if hex_str.len() != expected || !hex_str.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(DomainError::InvalidHash(hex_str.to_string()));
        }
        Ok(Self {
            algo,
            hex: hex_str.to_ascii_lowercase(),
        })
    }

    pub fn verify(&self, bytes: &[u8]) -> bool {
        match self.algo {
            HashAlgo::Sha256 => Self::sha256_bytes(bytes).hex == self.hex,
            HashAlgo::Blake3 => Self::blake3_bytes(bytes).hex == self.hex,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_stable() {
        let a = ContentHash::sha256_bytes(b"hello");
        let b = ContentHash::sha256_bytes(b"hello");
        assert_eq!(a, b);
        assert!(a.verify(b"hello"));
        assert!(!a.verify(b"world"));
    }
}
