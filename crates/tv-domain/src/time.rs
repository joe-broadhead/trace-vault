//! The clock the vault reads: current UTC time.

use chrono::{DateTime, Utc};

/// Current UTC timestamp. The single time primitive in the domain: the
/// `EventTime`/`OrderingConfidence`/`TimeSource` types that once lived here were
/// never referenced anywhere in the workspace.
pub fn now_utc() -> DateTime<Utc> {
    Utc::now()
}
