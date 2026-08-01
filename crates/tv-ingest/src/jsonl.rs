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
        let had_newline = buf.ends_with(b"\n");
        // Strip trailing newline if present for JSON parse.
        let mut line = buf;
        if had_newline {
            line.pop();
            if line.ends_with(b"\r") {
                line.pop();
            }
        }
        if line.is_empty() {
            if had_newline {
                // Emit an explicit blank-span record so verification has no gap
                // (audit re-P1-3: blank/delimiter bytes must be accounted).
                self.pos += n as u64;
                let content_hash = ContentHash::sha256_bytes(b"\n");
                return Ok(Some(JsonlRecord {
                    byte_start: start,
                    byte_end: self.pos,
                    line_bytes: b"\n".to_vec(),
                    content_hash,
                    json: Err("blank_line".into()),
                }));
            }
            // Empty partial at EOF — wait.
            self.reader.seek(SeekFrom::Start(start))?;
            self.pos = start;
            return Ok(None);
        }

        // Final buffer without newline: accept only if it is complete valid JSON
        // (closed file with no trailing newline). Incomplete mid-write JSON seeks
        // back and waits (does not advance cursor).
        if !had_newline {
            let complete = std::str::from_utf8(&line)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(s.trim()).ok())
                .is_some();
            if !complete {
                self.reader.seek(SeekFrom::Start(start))?;
                self.pos = start;
                return Ok(None);
            }
            // Valid final record without newline — ingest it.
        }

        self.pos += n as u64;
        let content_hash = ContentHash::sha256_bytes(&line);
        let json = match std::str::from_utf8(&line) {
            Ok(s) => serde_json::from_str(s).map_err(|e| e.to_string()),
            Err(_) => Err(format!("invalid utf-8 at {start}")),
        };
        Ok(Some(JsonlRecord {
            byte_start: start,
            byte_end: self.pos,
            line_bytes: line,
            content_hash,
            json,
        }))
    }
}

/// Chunk size for full consumed-prefix commitment (audit re-P0-4).
/// Entire prefix `[0, cursor_pos)` is hashed as consecutive chunks — not samples.
pub const PREFIX_CHUNK_BYTES: u64 = 65_536;

/// Cryptographic commitment over the entire consumed JSONL prefix.
///
/// Format: `v3:{cursor_pos}:{n_chunks}:{root_hex}` where `root_hex` is
/// SHA-256 of `chunk0_hash || chunk1_hash || …` (each chunk SHA-256 of raw bytes).
/// Empty string if `cursor_pos == 0`.
///
/// Any rewrite in the consumed range changes a chunk hash and thus the root.
pub fn cursor_boundary_digest(path: &Path, cursor_pos: u64) -> Result<String, JsonlError> {
    if cursor_pos == 0 {
        return Ok(String::new());
    }
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    if meta.len() < cursor_pos {
        return Err(JsonlError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "file shorter than cursor",
        )));
    }
    f.seek(SeekFrom::Start(0))?;
    let mut remaining = cursor_pos;
    let mut chunk_hashes: Vec<u8> = Vec::new();
    let mut n_chunks = 0u64;
    let mut buf = vec![0u8; PREFIX_CHUNK_BYTES as usize];
    while remaining > 0 {
        let want = remaining.min(PREFIX_CHUNK_BYTES) as usize;
        let mut got = 0usize;
        while got < want {
            match f.read(&mut buf[got..want]) {
                Ok(0) => {
                    return Err(JsonlError::Io(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "short read building prefix commitment",
                    )));
                }
                Ok(n) => got += n,
                Err(e) => return Err(e.into()),
            }
        }
        let h = ContentHash::sha256_bytes(&buf[..got]);
        // Fold hex into binary via hash of hex for stable length; use raw hex bytes.
        chunk_hashes.extend_from_slice(h.hex.as_bytes());
        n_chunks += 1;
        remaining -= got as u64;
    }
    let root = ContentHash::sha256_bytes(&chunk_hashes);
    Ok(format!("v3:{cursor_pos}:{n_chunks}:{}", root.hex))
}

/// Legacy multi-window digest (pre-v3). Kept for reading old cursor fingerprints
/// during one transition cycle; new commits always write v3.
pub fn cursor_boundary_digest_v2_sample(
    path: &Path,
    cursor_pos: u64,
) -> Result<String, JsonlError> {
    if cursor_pos == 0 {
        return Ok(String::new());
    }
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    if meta.len() < cursor_pos {
        return Err(JsonlError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "file shorter than cursor",
        )));
    }
    let window = 256u64.min(cursor_pos);
    let mut offsets = vec![0u64];
    if cursor_pos > window {
        offsets.push(cursor_pos / 4);
        offsets.push(cursor_pos / 2);
        offsets.push((cursor_pos * 3) / 4);
        offsets.push(cursor_pos.saturating_sub(window));
    }
    offsets.sort_unstable();
    offsets.dedup();
    let mut parts = Vec::new();
    for off in offsets {
        let start = off.min(cursor_pos.saturating_sub(window));
        f.seek(SeekFrom::Start(start))?;
        let mut buf = vec![0u8; window as usize];
        let mut got = 0usize;
        while got < buf.len() {
            match f.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) => return Err(e.into()),
            }
        }
        if got == 0 {
            continue;
        }
        buf.truncate(got);
        let h = ContentHash::sha256_bytes(&buf);
        parts.push(format!("{start}:{}", &h.hex[..16.min(h.hex.len())]));
    }
    if parts.is_empty() {
        return Ok(String::new());
    }
    Ok(ContentHash::sha256_bytes(parts.join("|").as_bytes()).hex)
}

/// Fingerprint file for generation tracking.
///
/// Format (v2): `size:mtime_ns:dev:inode:head64_sha256:tail64_sha256`
/// Legacy (v1) was `size:mtime_secs:head64_sha256` — still parsed by pipeline.
///
/// Stronger than size+second-mtime+head alone so same-second rewrites and
/// copy-truncate-regrow with unchanged first 64 bytes still trigger a reset
/// when device/inode or tail sample diverge (audit re-P0-3).
pub fn file_fingerprint(path: &Path) -> Result<String, JsonlError> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    let len = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let (dev, ino) = file_id_parts(&meta);

    let mut head = [0u8; 64];
    let n_head = f.read(&mut head)?;
    let head_h = ContentHash::sha256_bytes(&head[..n_head]);

    let mut tail = [0u8; 64];
    let n_tail = if len > 64 {
        use std::io::{Seek, SeekFrom};
        f.seek(SeekFrom::End(-64))?;
        f.read(&mut tail)?
    } else {
        // Whole file is the tail sample
        tail[..n_head].copy_from_slice(&head[..n_head]);
        n_head
    };
    let tail_h = ContentHash::sha256_bytes(&tail[..n_tail]);

    Ok(format!(
        "{}:{}:{}:{}:{}:{}",
        len, mtime_ns, dev, ino, head_h.hex, tail_h.hex
    ))
}

#[cfg(unix)]
fn file_id_parts(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn file_id_parts(_meta: &std::fs::Metadata) -> (u64, u64) {
    (0, 0)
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
        write!(f, r#"{{"id":1}}"#).unwrap();
        writeln!(f).unwrap();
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

    #[test]
    fn complete_final_record_without_newline_is_ingested() {
        let mut f = NamedTempFile::new().unwrap();
        write!(f, r#"{{"id":1}}"#).unwrap();
        writeln!(f).unwrap();
        write!(f, r#"{{"id":2,"done":true}}"#).unwrap(); // valid JSON, no trailing \n
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 1024 * 1024).unwrap();
        assert_eq!(r.next_record().unwrap().unwrap().json.unwrap()["id"], 1);
        let b = r.next_record().unwrap().unwrap();
        assert_eq!(b.json.unwrap()["id"], 2);
        assert!(r.next_record().unwrap().is_none());
    }

    #[test]
    fn prefix_commitment_changes_when_middle_rewritten() {
        let mut f = NamedTempFile::new().unwrap();
        // Build a multi-chunk prefix with deterministic content.
        let chunk = vec![b'A'; PREFIX_CHUNK_BYTES as usize];
        f.write_all(&chunk).unwrap();
        f.write_all(&chunk).unwrap();
        f.write_all(b"{\"tail\":1}\n").unwrap();
        f.flush().unwrap();
        let pos = f.as_file().metadata().unwrap().len();
        let d1 = cursor_boundary_digest(f.path(), pos).unwrap();
        assert!(d1.starts_with("v3:"), "{d1}");
        // Rewrite middle of first chunk only.
        use std::io::{Seek, SeekFrom};
        f.as_file_mut().seek(SeekFrom::Start(100)).unwrap();
        f.write_all(b"Z").unwrap();
        f.flush().unwrap();
        let d2 = cursor_boundary_digest(f.path(), pos).unwrap();
        assert_ne!(d1, d2, "middle rewrite must change prefix commitment");
    }
}
