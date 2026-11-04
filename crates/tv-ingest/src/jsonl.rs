//! Append-only JSONL reading from a byte cursor, and file fingerprints that
//! tell an append from a rewrite.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use tv_domain::hash::ContentHash;
use tv_domain::source::SourceCursor;

#[derive(Debug, thiserror::Error)]
pub enum JsonlError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// One line's bytes and hash. The adapter parses them; the reader does not.
#[derive(Debug, Clone)]
pub struct JsonlRecord {
    pub byte_start: u64,
    pub byte_end: u64,
    pub line_bytes: Vec<u8>,
    pub content_hash: ContentHash,
}

/// A line longer than the record limit. Its bytes were hashed while they
/// were skipped and never held in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OversizedLine {
    pub byte_start: u64,
    /// Past the newline, like [`JsonlRecord::byte_end`].
    pub byte_end: u64,
    /// SHA-256 hex of the bytes before the newline.
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub enum JsonlItem {
    Record(JsonlRecord),
    Oversized(OversizedLine),
}

pub struct JsonlReader {
    reader: BufReader<File>,
    pos: u64,
    max_record_bytes: usize,
}

/// One line read up to its newline or EOF. `Oversized` holds the running hash.
enum LineRead {
    Buffered(Vec<u8>),
    Oversized(Sha256),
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
        // `max_record_bytes` of zero would turn every line into an oversized stub.
        let max_record_bytes = max_record_bytes.max(1);
        Ok(Self {
            reader: BufReader::new(file),
            pos: start,
            max_record_bytes,
        })
    }

    pub fn position(&self) -> u64 {
        self.pos
    }

    /// Read up to and including the next newline. Past `max_record_bytes` the
    /// rest of the line is hashed, not buffered, so one huge line cannot
    /// exhaust memory. Returns the bytes consumed and whether a newline ended them.
    fn read_line_bounded(&mut self) -> Result<(LineRead, u64, bool), JsonlError> {
        let mut line = LineRead::Buffered(Vec::new());
        let mut total = 0u64;
        loop {
            let available = self.reader.fill_buf()?;
            if available.is_empty() {
                return Ok((line, total, false));
            }
            let newline = available.iter().position(|&b| b == b'\n');
            let n = newline.map_or(available.len(), |i| i + 1);
            let chunk = &available[..n];
            // The hash covers the line's content, not its newline.
            let content = &available[..newline.unwrap_or(n)];
            total += n as u64;
            line = match line {
                LineRead::Buffered(mut buf) if buf.len() + n <= self.max_record_bytes => {
                    buf.extend_from_slice(chunk);
                    LineRead::Buffered(buf)
                }
                LineRead::Buffered(buf) => {
                    let mut hasher = Sha256::new();
                    hasher.update(&buf);
                    hasher.update(content);
                    LineRead::Oversized(hasher)
                }
                LineRead::Oversized(mut hasher) => {
                    hasher.update(content);
                    LineRead::Oversized(hasher)
                }
            };
            self.reader.consume(n);
            if newline.is_some() {
                return Ok((line, total, true));
            }
        }
    }

    pub fn next_item(&mut self) -> Result<Option<JsonlItem>, JsonlError> {
        let start = self.pos;
        let (line, n, had_newline) = self.read_line_bounded()?;
        if n == 0 {
            return Ok(None);
        }
        let buf = match line {
            LineRead::Buffered(buf) => buf,
            LineRead::Oversized(_) if !had_newline => {
                // Possibly still being written: wait for its newline.
                self.reader.seek(SeekFrom::Start(start))?;
                return Ok(None);
            }
            LineRead::Oversized(hasher) => {
                self.pos += n;
                return Ok(Some(JsonlItem::Oversized(OversizedLine {
                    byte_start: start,
                    byte_end: self.pos,
                    sha256: hasher
                        .finalize()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect(),
                })));
            }
        };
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
                // Emit an explicit blank-span record so verification has no gap:
                // every byte up to the cursor belongs to some record.
                self.pos += n;
                let content_hash = ContentHash::sha256_bytes(b"\n");
                return Ok(Some(JsonlItem::Record(JsonlRecord {
                    byte_start: start,
                    byte_end: self.pos,
                    line_bytes: b"\n".to_vec(),
                    content_hash,
                })));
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

        self.pos += n;
        let content_hash = ContentHash::sha256_bytes(&line);
        Ok(Some(JsonlItem::Record(JsonlRecord {
            byte_start: start,
            byte_end: self.pos,
            line_bytes: line,
            content_hash,
        })))
    }
}

/// Chunk size for full consumed-prefix commitment.
/// Entire prefix `[0, cursor_pos)` is hashed as consecutive chunks — not samples,
/// so an edit anywhere in already-ingested bytes is detected.
const PREFIX_CHUNK_BYTES: u64 = 65_536;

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
    #[cfg(test)]
    PREFIX_DIGESTS.with(|n| n.set(n.get() + 1));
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

#[cfg(test)]
thread_local! {
    static PREFIX_DIGESTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Prefix digests computed on this thread (tests only).
#[cfg(test)]
pub(crate) fn prefix_digests() -> u64 {
    PREFIX_DIGESTS.with(|n| n.get())
}

/// Fingerprint file for generation tracking.
///
/// Format (v2): `size:mtime_ns:dev:inode:head64_sha256:tail64_sha256`
/// Legacy (v1) was `size:mtime_secs:head64_sha256` — still parsed by pipeline.
///
/// Stronger than size+second-mtime+head alone so same-second rewrites and
/// copy-truncate-regrow with unchanged first 64 bytes still trigger a reset
/// when device/inode or tail sample diverge.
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
    let (dev, ino) = file_id_parts(&f, &meta)?;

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
fn file_id_parts(_f: &File, meta: &std::fs::Metadata) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Ok((meta.dev(), meta.ino()))
}

/// The volume serial number and file index, Windows' `dev:inode`. A file
/// renamed over the source has its own index, so a replacement is seen.
#[cfg(windows)]
fn file_id_parts(f: &File, _meta: &std::fs::Metadata) -> std::io::Result<(u64, u64)> {
    let info = winapi_util::file::information(f)?;
    Ok((info.volume_serial_number(), info.file_index()))
}

#[cfg(not(any(unix, windows)))]
fn file_id_parts(_f: &File, _meta: &std::fs::Metadata) -> std::io::Result<(u64, u64)> {
    Ok((0, 0))
}

/// The `dev:inode` pair of a v2 fingerprint. `None` when it is unknown: a v1
/// fingerprint has none, and `0:0` is what a platform without a file identity
/// recorded (Windows, before it used the volume serial and file index).
pub(crate) fn fingerprint_identity(fp: &str) -> Option<(&str, &str)> {
    let parts: Vec<&str> = fp.split(':').collect();
    if parts.len() < 6 || (parts[2], parts[3]) == ("0", "0") {
        return None;
    }
    Some((parts[2], parts[3]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;
    use tv_domain::source::SourceCursor;

    fn next_record(r: &mut JsonlReader) -> Option<JsonlRecord> {
        match r.next_item().unwrap()? {
            JsonlItem::Record(rec) => Some(rec),
            JsonlItem::Oversized(o) => panic!("unexpected oversized line {o:?}"),
        }
    }

    fn json(rec: JsonlRecord) -> Value {
        serde_json::from_slice(&rec.line_bytes).unwrap()
    }

    #[test]
    fn resume_from_cursor() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, r#"{{"id":1}}"#).unwrap();
        writeln!(f, r#"{{"id":2}}"#).unwrap();
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 1024 * 1024).unwrap();
        let a = next_record(&mut r).unwrap();
        assert!(serde_json::from_slice::<Value>(&a.line_bytes).is_ok());
        let pos = r.position();
        let cur = SourceCursor {
            position: pos.to_string(),
            generation: 1,
            content_fingerprint: None,
        };
        let mut r2 = JsonlReader::open(f.path(), &cur, 1024 * 1024).unwrap();
        let b = next_record(&mut r2).unwrap();
        assert_eq!(json(b)["id"], 2);
        assert!(next_record(&mut r2).is_none());
    }

    #[test]
    fn partial_final_line_does_not_advance() {
        let mut f = NamedTempFile::new().unwrap();
        write!(f, r#"{{"id":1}}"#).unwrap();
        writeln!(f).unwrap();
        write!(f, r#"{{"id":2,"partial":"#).unwrap(); // incomplete at EOF
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 1024 * 1024).unwrap();
        let a = next_record(&mut r).unwrap();
        assert_eq!(json(a)["id"], 1);
        let pos_after = r.position();
        assert!(next_record(&mut r).is_none());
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
        assert_eq!(json(next_record(&mut r).unwrap())["id"], 1);
        let b = next_record(&mut r).unwrap();
        assert_eq!(json(b)["id"], 2);
        assert!(next_record(&mut r).is_none());
    }

    #[test]
    fn oversized_line_is_hashed_as_a_stub_and_the_reader_moves_on() {
        let mut f = NamedTempFile::new().unwrap();
        let big = format!(r#"{{"blob":"{}"}}"#, "x".repeat(200));
        writeln!(f, r#"{{"id":1}}"#).unwrap();
        writeln!(f, "{big}").unwrap();
        writeln!(f, r#"{{"id":3}}"#).unwrap();
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 64).unwrap();
        assert_eq!(json(next_record(&mut r).unwrap())["id"], 1);
        let start = r.position();
        let Some(JsonlItem::Oversized(o)) = r.next_item().unwrap() else {
            panic!("the long line must come back as an oversized stub");
        };
        assert_eq!(o.byte_start, start);
        assert_eq!(o.byte_end, start + big.len() as u64 + 1);
        assert_eq!(o.sha256, ContentHash::sha256_bytes(big.as_bytes()).hex);
        assert_eq!(r.position(), o.byte_end, "the cursor must move past it");
        assert_eq!(json(next_record(&mut r).unwrap())["id"], 3);
        assert!(r.next_item().unwrap().is_none());
    }

    #[test]
    fn oversized_line_without_newline_waits() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, r#"{{"id":1}}"#).unwrap();
        write!(f, r#"{{"blob":"{}"}}"#, "x".repeat(200)).unwrap();
        f.flush().unwrap();
        let mut r = JsonlReader::open(f.path(), &SourceCursor::start(), 64).unwrap();
        next_record(&mut r).unwrap();
        let pos = r.position();
        assert!(r.next_item().unwrap().is_none());
        assert_eq!(
            r.position(),
            pos,
            "a line still being written must not advance"
        );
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
