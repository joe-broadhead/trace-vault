//! Content hashes: the algorithm and hex digest stored with every raw record.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Content-addressed digest. SHA-256 is the only algorithm.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ContentHash {
    pub algo: HashAlgo,
    pub hex: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HashAlgo {
    Sha256,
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

    pub fn verify(&self, bytes: &[u8]) -> bool {
        match self.algo {
            HashAlgo::Sha256 => Self::sha256_bytes(bytes).hex == self.hex,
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

    #[test]
    fn unknown_algorithm_is_rejected() {
        let ok: ContentHash = serde_json::from_str(r#"{"algo":"sha256","hex":"00"}"#).unwrap();
        assert_eq!(ok.algo, HashAlgo::Sha256);
        for algo in ["blake3", "md5", ""] {
            let text = format!(r#"{{"algo":"{algo}","hex":"00"}}"#);
            assert!(
                serde_json::from_str::<ContentHash>(&text).is_err(),
                "{algo} must not deserialize"
            );
        }
    }
}
