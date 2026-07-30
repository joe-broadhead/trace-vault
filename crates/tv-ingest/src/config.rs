use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestConfig {
    pub roots: Vec<PathBuf>,
    pub providers: Option<Vec<String>>,
    pub batch_size: usize,
    pub inline_threshold: usize,
    pub fail_fast: bool,
    pub max_record_bytes: usize,
    pub force_rescan: bool,
}

impl Default for IngestConfig {
    fn default() -> Self {
        Self {
            roots: vec![],
            providers: None,
            batch_size: 64,
            inline_threshold: 64 * 1024,
            fail_fast: false,
            max_record_bytes: 16 * 1024 * 1024,
            force_rescan: false,
        }
    }
}
