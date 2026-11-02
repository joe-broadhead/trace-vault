//! Concatenated Zstandard frames used by dsh session logs.
//!
//! Each complete frame is an ordinary checksummed zstd frame. A torn final
//! frame is not decoded. The plaintext is newline-delimited JSON.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const ZSTD_MAGIC: u32 = 0xFD2F_B528;

#[derive(Debug, thiserror::Error)]
pub enum ZstdJsonlError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("zstd: {0}")]
    Zstd(String),
    #[error("{0}")]
    Corrupt(String),
}

pub fn is_zstd_jsonl(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.ends_with(".jsonl.zstd") || name.ends_with(".jsonl.zst")
}

#[cfg(test)]
thread_local! {
    static DECODES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Logs decoded on this thread (tests only).
#[cfg(test)]
pub(crate) fn decodes() -> u64 {
    DECODES.with(|n| n.get())
}

/// Decode every complete frame into `out`, one frame at a time. A trailing
/// incomplete frame is left for a later read.
fn decode_complete_frames(bytes: &[u8], out: &mut impl Write) -> Result<(), ZstdJsonlError> {
    #[cfg(test)]
    DECODES.with(|n| n.set(n.get() + 1));
    for (start, end) in scan_complete_frames(bytes)? {
        zstd::stream::copy_decode(&bytes[start..end], &mut *out)
            .map_err(|e| ZstdJsonlError::Zstd(e.to_string()))?;
    }
    Ok(())
}

/// Write the decoded JSONL to a new file under `dest_dir`. The plaintext is
/// streamed to disk; it is never held in memory whole.
pub fn snapshot_zstd_jsonl(source: &Path, dest_dir: &Path) -> Result<PathBuf, ZstdJsonlError> {
    fs::create_dir_all(dest_dir)?;
    let bytes = fs::read(source)?;
    let dest = dest_dir.join(format!("snap-{}.jsonl", Uuid::new_v4()));
    let written = fs::File::create(&dest)
        .map_err(ZstdJsonlError::Io)
        .and_then(|file| {
            let mut out = std::io::BufWriter::new(file);
            decode_complete_frames(&bytes, &mut out)?;
            out.flush()?;
            Ok(())
        });
    if let Err(e) = written {
        let _ = fs::remove_file(&dest);
        return Err(e);
    }
    Ok(dest)
}

/// Byte ranges `[start, end)` of structurally complete frames.
fn scan_complete_frames(buffer: &[u8]) -> Result<Vec<(usize, usize)>, ZstdJsonlError> {
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while offset < buffer.len() {
        let start = offset;
        if buffer.len() - offset < 4 {
            break;
        }
        let magic = u32::from_le_bytes(buffer[offset..offset + 4].try_into().unwrap());
        if magic != ZSTD_MAGIC {
            return Err(ZstdJsonlError::Corrupt(format!(
                "invalid zstd frame magic at byte {offset}"
            )));
        }
        offset += 4;
        if offset >= buffer.len() {
            break;
        }
        let descriptor = buffer[offset];
        offset += 1;
        if descriptor & 0b0001_1000 != 0 {
            return Err(ZstdJsonlError::Corrupt(format!(
                "reserved zstd frame-header bit at byte {}",
                offset - 1
            )));
        }
        let content_size_flag = descriptor >> 6;
        let single_segment = descriptor & 0b0010_0000 != 0;
        let checksum = descriptor & 0b0000_0100 != 0;
        let dictionary_flag = descriptor & 0b0000_0011;
        let dictionary_bytes = if dictionary_flag == 3 {
            4
        } else {
            dictionary_flag as usize
        };
        let content_size_bytes = if content_size_flag == 0 {
            if single_segment {
                1
            } else {
                0
            }
        } else {
            1usize << content_size_flag
        };
        let window_byte = if single_segment { 0 } else { 1 };
        let header_left = window_byte + dictionary_bytes + content_size_bytes;
        if buffer.len() - offset < header_left {
            break;
        }
        offset += header_left;
        let mut complete = true;
        loop {
            if buffer.len() - offset < 3 {
                complete = false;
                break;
            }
            let block_header =
                u32::from_le_bytes([buffer[offset], buffer[offset + 1], buffer[offset + 2], 0]);
            offset += 3;
            let last_block = block_header & 1 != 0;
            let block_type = (block_header >> 1) & 0b11;
            let block_size = (block_header >> 3) as usize;
            if block_type == 3 {
                return Err(ZstdJsonlError::Corrupt(format!(
                    "reserved zstd block type at byte {}",
                    offset - 3
                )));
            }
            let payload_bytes = if block_type == 1 { 1 } else { block_size };
            if buffer.len() - offset < payload_bytes {
                complete = false;
                break;
            }
            offset += payload_bytes;
            if last_block {
                break;
            }
        }
        if !complete {
            break;
        }
        if checksum {
            if buffer.len() - offset < 4 {
                break;
            }
            offset += 4;
        }
        frames.push((start, offset));
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn frame(plain: &[u8]) -> Vec<u8> {
        let mut enc = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        enc.include_checksum(true).unwrap();
        enc.write_all(plain).unwrap();
        enc.finish().unwrap()
    }

    #[test]
    fn decodes_concatenated_frames_and_ignores_a_torn_tail() {
        let mut bytes = frame(b"{\"type\":\"user/message\",\"seq\":1}\n");
        bytes.extend(frame(b"{\"type\":\"tool/call\",\"seq\":2}\n"));
        let torn = &frame(b"{\"type\":\"assistant/message\",\"seq\":3}\n")[..6];
        bytes.extend_from_slice(torn);
        let mut plain = Vec::new();
        decode_complete_frames(&bytes, &mut plain).unwrap();
        let text = String::from_utf8(plain).unwrap();
        assert!(text.contains("\"seq\":1"));
        assert!(text.contains("\"seq\":2"));
        assert!(!text.contains("\"seq\":3"));
    }

    #[test]
    fn rejects_a_bad_magic() {
        let err = decode_complete_frames(b"notz", &mut Vec::new()).unwrap_err();
        assert!(err.to_string().contains("magic"));
    }
}
