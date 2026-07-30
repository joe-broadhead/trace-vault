use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use tv_domain::hash::ContentHash;
use tv_domain::source::SourceCursor;

#[derive(Debug, thiserror::Error)]
pub enum JsonlError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("record exceeds max size {0}")]
    TooLarge(usize),
    #[error("invalid utf-8 at offset {0}")]
    InvalidUtf8(u64),
}

#[derive(Debug, Clone)]
pub struct JsonlRecord {
    pub byte_start: u64,
    pub byte_end: u64,
    pub line_bytes: Vec<u8>,
    pub content_hash: ContentHash,
    pub json: Result<Value, String>,
}

pub struct JsonlReader {
    reader: BufReader<File>,
    pos: u64,
    max_record_bytes: usize,
}

impl JsonlReader {
    pub fn open(
        path: &Path,
        cursor: &SourceCursor,
        max_record_bytes: usize,
    ) -> Result<Self, JsonlError> {
        let mut file = File::open(path)?;
        // Read-only open — File::open is read-only.
        let start: u64 = cursor.position.parse().unwrap_or(0);
        // Truncation detection: if file smaller than cursor, caller must reset generation.
        let len = file.metadata()?.len();
        let start = if start > len { 0 } else { start };
        file.seek(SeekFrom::Start(start))?;
        Ok(Self {
            reader: BufReader::new(file),
            pos: start,
            max_record_bytes,
        })
    }

    pub fn position(&self) -> u64 {
        self.pos
    }

    pub fn next_record(&mut self) -> Result<Option<JsonlRecord>, JsonlError> {
        let mut buf = Vec::new();
        let start = self.pos;
        let n = self.reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            return Ok(None);
        }
        if buf.len() > self.max_record_bytes {
            return Err(JsonlError::TooLarge(buf.len()));
        }
        // Incomplete final line at EOF (no trailing newline): do NOT advance the
        // cursor. Live writers commonly leave a partial JSON object mid-line; if we
        // committed past it, the completed record would be permanently lost.
        if !buf.ends_with(b"\n") {
            // Seeking BufReader discards its internal buffer and rewinds the file.
            self.reader.seek(SeekFrom::Start(start))?;
            self.pos = start;
            return Ok(None);
        }
        self.pos += n as u64;
        // strip trailing newline
        if buf.ends_with(b"\n") {
            buf.pop();
            if buf.ends_with(b"\r") {
                buf.pop();
            }
        }
        if buf.is_empty() {
            return self.next_record();
        }
        let content_hash = ContentHash::sha256_bytes(&buf);
        let json = match std::str::from_utf8(&buf) {
            Ok(s) => serde_json::from_str(s).map_err(|e| e.to_string()),
            Err(_) => Err(format!("invalid utf-8 at {start}")),
        };
        Ok(Some(JsonlRecord {
            byte_start: start,
            byte_end: self.pos,
            line_bytes: buf,
            content_hash,
            json,
        }))
    }
}

/// Fingerprint file for generation tracking (size + mtime + first/last hash sample).
pub fn file_fingerprint(path: &Path) -> Result<String, JsonlError> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    let mut head = [0u8; 64];
    let n = f.read(&mut head)?;
    let h = ContentHash::sha256_bytes(&head[..n]);
    Ok(format!(
        "{}:{}:{}",
        meta.len(),
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0),
        h.hex
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use tv_domain::source::SourceCursor;

    #[test]
    fn resume_from_cursor() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, r#"{{"id":1}}"#).unwrap();
        writeln!(f, r#"{{"id":2}}"#).unwrap();
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 1024 * 1024).unwrap();
        let a = r.next_record().unwrap().unwrap();
        assert!(a.json.is_ok());
        let pos = r.position();
        let cur = SourceCursor {
            position: pos.to_string(),
            generation: 1,
            content_fingerprint: None,
        };
        let mut r2 = JsonlReader::open(f.path(), &cur, 1024 * 1024).unwrap();
        let b = r2.next_record().unwrap().unwrap();
        assert_eq!(b.json.unwrap()["id"], 2);
        assert!(r2.next_record().unwrap().is_none());
    }

    #[test]
    fn partial_final_line_does_not_advance() {
        let mut f = NamedTempFile::new().unwrap();
        write!(f, r#"{{"id":1}}"#).unwrap(); // no trailing newline
        write!(f, "\n").unwrap();
        write!(f, r#"{{"id":2,"partial":"#).unwrap(); // incomplete at EOF
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 1024 * 1024).unwrap();
        let a = r.next_record().unwrap().unwrap();
        assert_eq!(a.json.unwrap()["id"], 1);
        let pos_after = r.position();
        assert!(r.next_record().unwrap().is_none());
        assert_eq!(
            r.position(),
            pos_after,
            "partial tail must not advance cursor"
        );
    }
}
