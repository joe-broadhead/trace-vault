//! At-rest encryption of oversized records (ADR 0012).
//!
//! When encryption is enabled, a record whose payload is promoted to a blob
//! keeps no plaintext copy in `vault.sqlite3`:
//!
//! - `raw_records.payload_json` is a blob pointer and `native_json` is NULL;
//! - `events.payload_json` is a sealed stub (`payload_sealed = 1`): either a
//!   pointer to the raw blob, when the payload is exactly the raw JSON, or
//!   AES-GCM ciphertext of the payload;
//! - `tool_executions.metadata_json` is a sealed stub (`metadata_sealed = 1`)
//!   that keeps only the raw-record provenance ids in clear text.
//!
//! Readers open sealed values with [`Vault::open_sealed`].

use crate::keys::{self, KeyOrigin, KeySource, VaultKey};
use crate::security::{
    decode_blob, decrypt_blob, encrypt_blob, sync_dir, write_file_atomic, AES_GCM,
};
use crate::vault::{StoreError, Vault};
use rusqlite::{params, OptionalExtension};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use tv_domain::hash::{ContentHash, HashAlgo};
use tv_domain::raw::RawPayload;

/// Key of the sealed marker object inside a stub.
pub(crate) const SEALED_FIELD: &str = "tv_sealed";
/// Stub for an event payload that equals its raw record's JSON.
pub(crate) const RAW_POINTER_STUB: &str = r#"{"tv_sealed":{"v":1,"from":"raw"}}"#;
/// Tool metadata keys that stay in clear text so deletion by provenance can
/// find the row.
const TOOL_PROVENANCE_KEYS: [&str; 3] = [
    "call_raw_record_ids",
    "result_raw_record_ids",
    "raw_record_ids",
];
/// `vault_config` key: index redacted text of sealed records in FTS.
pub const INDEX_SEALED_CONFIG: &str = "index_sealed_payloads";

/// Ciphertext stub. `extra` keys stay in clear text beside the marker.
pub(crate) fn seal_json_text(
    key: &VaultKey,
    plaintext: &str,
    extra: Map<String, Value>,
) -> Result<String, StoreError> {
    let ct = encrypt_blob(key, plaintext.as_bytes())?;
    let mut obj = extra;
    obj.insert(
        SEALED_FIELD.into(),
        serde_json::json!({
            "v": 1,
            "ct": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, ct),
        }),
    );
    Ok(Value::Object(obj).to_string())
}

/// Sealed stub for tool metadata, keeping the provenance arrays readable.
pub(crate) fn seal_tool_metadata(key: &VaultKey, meta: &Value) -> Result<String, StoreError> {
    let mut extra = Map::new();
    for k in TOOL_PROVENANCE_KEYS {
        if let Some(v) = meta.get(k) {
            extra.insert(k.into(), v.clone());
        }
    }
    seal_json_text(key, &meta.to_string(), extra)
}

/// Raw JSON text of a stored payload, normalised through `serde_json` so a
/// sealed payload opens to exactly the text the plaintext path would store.
fn normalised_json(bytes: &[u8]) -> Result<String, StoreError> {
    let v: Value = serde_json::from_slice(bytes)
        .map_err(|e| StoreError::Invalid(format!("sealed raw payload is not JSON: {e}")))?;
    Ok(v.to_string())
}

#[derive(Debug, serde::Serialize)]
pub struct EncryptionEnabled {
    pub algo: &'static str,
    pub source: KeySource,
    pub key_location: String,
    pub key_fingerprint: String,
    /// False when an existing key at the location was adopted.
    pub key_created: bool,
    /// Plaintext blobs written before encryption was enabled.
    pub plaintext_blobs: i64,
    pub warnings: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct KeyMoved {
    pub from: KeySource,
    pub to: KeySource,
    pub key_location: String,
    pub key_fingerprint: String,
    /// The in-vault `keys/master.key` was removed after the move.
    pub removed_in_vault_key: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct EncryptionStatus {
    pub enabled: bool,
    pub algo: Option<String>,
    pub source: Option<KeySource>,
    pub key_fingerprint: Option<String>,
    /// Where the key was actually loaded from on this run.
    pub key_origin: Option<KeyOrigin>,
    pub key_ok: bool,
    pub key_error: Option<String>,
    /// Blobs stored without encryption (written before encryption was enabled).
    pub plaintext_blobs: i64,
    /// Blob-promoted raw records that still have a plaintext `native_json` copy.
    pub unsealed_raw_records: i64,
    pub sealed_events: i64,
    pub index_sealed_payloads: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct ReencryptReport {
    pub dry_run: bool,
    pub blobs_encrypted: u64,
    pub raw_records_sealed: u64,
    pub events_sealed: u64,
    pub tools_sealed: u64,
    pub search_docs_removed: u64,
    pub stale_files_removed: u64,
}

impl Vault {
    /// Enable encryption with a key from `source`. An existing key at the
    /// source is adopted; otherwise a new key is generated there. Refuses when
    /// encryption is already enabled.
    pub fn enable_encryption(&self, source: KeySource) -> Result<EncryptionEnabled, StoreError> {
        let meta = keys::read_meta(self.conn())?;
        if meta.get("enabled").map(String::as_str) == Some("1") {
            let fp = meta
                .get("key_fingerprint")
                .map(|f| keys::short_fingerprint(f).to_string())
                .unwrap_or_else(|| "unpinned".into());
            return Err(StoreError::Invalid(format!(
                "encryption is already enabled (key {fp}); see `trace-vault encrypt-key --status`, or pass --key-file/--keychain to move the key"
            )));
        }
        let (key, key_created) = keys::provision(self.keys.runner(), &self.root, &source)?;
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO encryption_meta(key, value) VALUES ('algo', ?1)",
            params![crate::security::ENCRYPTION_ALGO],
        )?;
        keys::write_source_meta(&tx, &source, &key)?;
        tx.execute(
            "INSERT OR REPLACE INTO encryption_meta(key, value) VALUES ('enabled', '1')",
            [],
        )?;
        tx.commit()?;
        self.keys.clear();
        let plaintext_blobs = self.plaintext_blob_count()?;
        let mut warnings = Vec::new();
        if source == KeySource::Vault {
            warnings.push(
                "the key is stored inside the vault (keys/master.key): anyone who can read the vault directory can read the key. Prefer --key-file or --keychain."
                    .into(),
            );
        }
        if plaintext_blobs > 0 {
            warnings.push(format!(
                "{plaintext_blobs} blob(s) were written before encryption; run `trace-vault encrypt-key --reencrypt` to encrypt them"
            ));
        }
        warnings.push(
            "back up the key separately: `backup` does not copy it unless --include-key is given"
                .into(),
        );
        self.audit(
            "encryption_enabled",
            serde_json::json!({
                "algo": crate::security::ENCRYPTION_ALGO,
                "key_source": source.label(),
                "key_fingerprint": keys::short_fingerprint(key.fingerprint()),
                "key_created": key_created,
            }),
        )?;
        Ok(EncryptionEnabled {
            algo: crate::security::ENCRYPTION_ALGO,
            key_location: source.describe(&self.root),
            source,
            key_fingerprint: key.fingerprint().to_string(),
            key_created,
            plaintext_blobs,
            warnings,
        })
    }

    /// Move the vault's key to another source (for example out of the vault).
    /// The key itself does not change: it is written to `to`, read back,
    /// checked against the pin, and only then recorded as the source. A key
    /// moved out of the vault is removed from `keys/master.key`; a key moved
    /// from a file or the keychain is left there for the operator to delete.
    pub fn move_key(&self, to: KeySource) -> Result<KeyMoved, StoreError> {
        let key = self.keys.require_key(self.conn(), &self.root)?;
        let from = keys::configured_source(&keys::read_meta(self.conn())?)?;
        if from == to {
            return Err(StoreError::Invalid(format!(
                "the key is already at {}",
                to.describe(&self.root)
            )));
        }
        keys::place(self.keys.runner(), &self.root, &to, &key)?;
        let tx = self.conn().unchecked_transaction()?;
        keys::write_source_meta(&tx, &to, &key)?;
        tx.commit()?;
        self.keys.clear();
        let mut warnings = Vec::new();
        let removed_in_vault_key = from == KeySource::Vault;
        if removed_in_vault_key {
            let old = keys::vault_key_path(&self.root);
            fs::remove_file(&old)?;
            if let Some(dir) = old.parent() {
                sync_dir(dir)?;
            }
        } else {
            warnings.push(format!(
                "the key is still at {}; remove it once the new location is backed up",
                from.describe(&self.root)
            ));
        }
        warnings.push("back up the key at its new location".into());
        self.audit(
            "encryption_key_moved",
            serde_json::json!({
                "from": from.label(),
                "to": to.label(),
                "key_fingerprint": keys::short_fingerprint(key.fingerprint()),
            }),
        )?;
        Ok(KeyMoved {
            key_location: to.describe(&self.root),
            from,
            to,
            key_fingerprint: key.fingerprint().to_string(),
            removed_in_vault_key,
            warnings,
        })
    }

    pub fn encryption_status(&self) -> Result<EncryptionStatus, StoreError> {
        let meta = keys::read_meta(self.conn())?;
        let enabled = meta.get("enabled").map(String::as_str) == Some("1");
        let (key_ok, key_error) = if enabled {
            match self.keys.active_key(self.conn(), &self.root) {
                Ok(_) => (true, None),
                Err(e) => (false, Some(e.to_string())),
            }
        } else {
            (false, None)
        };
        let source = if enabled {
            keys::configured_source(&meta).ok()
        } else {
            None
        };
        let count = |sql: &str| -> Result<i64, StoreError> {
            Ok(self.conn().query_row(sql, [], |r| r.get(0))?)
        };
        let plaintext_blobs = if enabled {
            self.plaintext_blob_count()?
        } else {
            0
        };
        let unsealed_raw_records = if enabled {
            count(
                "SELECT COUNT(*) FROM raw_records
                 WHERE native_json IS NOT NULL AND payload_json LIKE '{\"blob\":%'",
            )?
        } else {
            0
        };
        let sealed_events = count("SELECT COUNT(*) FROM events WHERE payload_sealed=1")?;
        let index_sealed_payloads = self.index_sealed_payloads()?;
        let mut warnings = Vec::new();
        if source == Some(KeySource::Vault) {
            warnings.push(
                "key is stored inside the vault: it protects copies of vault.sqlite3 and blobs/ that leave without keys/, nothing more".into(),
            );
        }
        if let Some(KeyOrigin::EnvOverride { path }) = self.keys.origin() {
            warnings.push(format!(
                "key loaded from {}={} instead of the configured source",
                keys::KEY_FILE_ENV,
                path.display()
            ));
        }
        if plaintext_blobs > 0 || unsealed_raw_records > 0 {
            warnings.push(
                "plaintext from before encryption remains; run `trace-vault encrypt-key --reencrypt`"
                    .into(),
            );
        }
        if index_sealed_payloads {
            warnings.push(format!(
                "{INDEX_SEALED_CONFIG} is on: redacted text of encrypted records is stored in the search index"
            ));
        }
        Ok(EncryptionStatus {
            enabled,
            algo: meta.get("algo").cloned(),
            source,
            key_fingerprint: meta.get("key_fingerprint").cloned(),
            key_origin: self.keys.origin(),
            key_ok,
            key_error,
            plaintext_blobs,
            unsealed_raw_records,
            sealed_events,
            index_sealed_payloads,
            warnings,
        })
    }

    fn plaintext_blob_count(&self) -> Result<i64, StoreError> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM blobs WHERE compression IS NULL OR compression != 'aes-gcm'",
            [],
            |r| r.get(0),
        )?)
    }

    /// Whether the operator opted in to indexing redacted text of sealed
    /// records (`vault_config` `index_sealed_payloads`).
    pub fn index_sealed_payloads(&self) -> Result<bool, StoreError> {
        Ok(self
            .get_config(INDEX_SEALED_CONFIG)?
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true")))
    }

    /// The active key, or `None` when encryption is disabled. Fails closed on
    /// a missing or mismatched key.
    pub(crate) fn active_key(&self) -> Result<Option<VaultKey>, StoreError> {
        self.keys.active_key(self.conn(), &self.root)
    }

    /// Plaintext JSON of a sealed column value. `content_hash_hex` is the
    /// row's content hash; a raw-pointer stub opens the blob with that hash.
    pub fn open_sealed(&self, stored: &str, content_hash_hex: &str) -> Result<String, StoreError> {
        let v: Value = serde_json::from_str(stored)
            .map_err(|_| StoreError::Invalid("sealed value is not a JSON stub".into()))?;
        let marker = v
            .get(SEALED_FIELD)
            .ok_or_else(|| StoreError::Invalid("sealed value has no tv_sealed marker".into()))?;
        if marker.get("from").and_then(Value::as_str) == Some("raw") {
            let bytes = self.get_blob_secure(&ContentHash {
                algo: HashAlgo::Sha256,
                hex: content_hash_hex.to_string(),
            })?;
            return normalised_json(&bytes);
        }
        let ct = marker
            .get("ct")
            .and_then(Value::as_str)
            .ok_or_else(|| StoreError::Invalid("sealed stub has neither from nor ct".into()))?;
        let ct = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, ct)
            .map_err(|_| StoreError::Invalid("sealed stub ciphertext is not base64".into()))?;
        let key = self.keys.require_key(self.conn(), &self.root)?;
        let pt = decrypt_blob(&key, &ct)?;
        String::from_utf8(pt).map_err(|_| StoreError::Invalid("sealed value is not UTF-8".into()))
    }

    /// `stored` as-is, or its opened plaintext when the row is sealed.
    pub fn open_payload<'a>(
        &self,
        stored: &'a str,
        sealed: bool,
        content_hash_hex: &str,
    ) -> Result<Cow<'a, str>, StoreError> {
        if sealed {
            Ok(Cow::Owned(self.open_sealed(stored, content_hash_hex)?))
        } else {
            Ok(Cow::Borrowed(stored))
        }
    }

    /// Encrypt what was stored before encryption was enabled: plaintext blobs,
    /// and the plaintext SQLite copies (`native_json`, event payloads, tool
    /// metadata) of blob-promoted records. Freed pages are zeroed and the WAL
    /// truncated so the old plaintext does not linger in the database file.
    pub fn reencrypt(&self, dry_run: bool) -> Result<ReencryptReport, StoreError> {
        let key = self.keys.require_key(self.conn(), &self.root)?;
        let mut rep = ReencryptReport {
            dry_run,
            ..Default::default()
        };
        let blobs_root = self.root.join("blobs");

        // Plaintext from a reencrypt that crashed after its commit.
        let stale: Vec<PathBuf> = {
            let mut stmt = self
                .conn()
                .prepare("SELECT hash_hex, path FROM blobs WHERE compression='aes-gcm'")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in rows {
                let (hex, rel) = row?;
                let default_rel = format!("{}/{}", &hex[..2], hex);
                if rel != default_rel && blobs_root.join(&default_rel).is_file() {
                    out.push(blobs_root.join(default_rel));
                }
            }
            out
        };

        let plain: Vec<(String, String, Option<String>)> = {
            let mut stmt = self.conn().prepare(
                "SELECT hash_hex, path, compression FROM blobs
                 WHERE compression IS NULL OR compression != 'aes-gcm' ORDER BY hash_hex",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let unsealed: Vec<(String, String, String)> = {
            let mut stmt = self.conn().prepare(
                "SELECT id, content_hash_hex, payload_json FROM raw_records
                 WHERE native_json IS NOT NULL AND payload_json LIKE '{\"blob\":%'",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        if dry_run {
            rep.blobs_encrypted = plain.len() as u64;
            rep.raw_records_sealed = unsealed.len() as u64;
            rep.stale_files_removed = stale.len() as u64;
            return Ok(rep);
        }
        for path in stale {
            fs::remove_file(&path)?;
            rep.stale_files_removed += 1;
        }

        // 1. Blobs: write the ciphertext to a new path, switch the catalog in
        //    one transaction, then remove the plaintext file. A crash leaves
        //    either the old consistent state or a stale plaintext file that the
        //    next run removes.
        for (hex, rel, compression) in plain {
            let Some(rel) = crate::security::confined_blob_rel(&rel).map(str::to_string) else {
                return Err(StoreError::Invalid(format!(
                    "blob path not confined: {rel:?}"
                )));
            };
            let old = blobs_root.join(&rel);
            let pt = decode_blob(&fs::read(&old)?, compression.as_deref(), None)?;
            if ContentHash::sha256_bytes(&pt).hex != hex {
                return Err(StoreError::Invalid(format!(
                    "blob {hex} does not match its hash; run `trace-vault verify` and re-ingest before re-encrypting"
                )));
            }
            let new_rel = format!("{}/{}.tv02", &hex[..2], hex);
            write_file_atomic(&blobs_root.join(&new_rel), &encrypt_blob(&key, &pt)?)?;
            let tx = self.conn().unchecked_transaction()?;
            tx.execute(
                "UPDATE blobs SET compression=?2, path=?3 WHERE hash_hex=?1",
                params![hex, AES_GCM, new_rel],
            )?;
            tx.execute(
                "UPDATE raw_records SET payload_json=json_set(payload_json, '$.blob.compression', ?2)
                 WHERE content_hash_hex=?1 AND json_extract(payload_json, '$.blob.hash.hex')=?1",
                params![hex, AES_GCM],
            )?;
            tx.commit()?;
            fs::remove_file(&old)?;
            if let Some(dir) = old.parent() {
                sync_dir(dir)?;
            }
            rep.blobs_encrypted += 1;
        }

        // 2. SQLite copies of blob-promoted records.
        let index_sealed = self.index_sealed_payloads()?;
        // Zero the pages freed by replacing plaintext with stubs.
        self.conn().execute_batch("PRAGMA secure_delete = ON;")?;
        let tx = self.conn().unchecked_transaction()?;
        for (raw_id, content_hash, payload_json) in unsealed {
            let raw_text = match serde_json::from_str::<RawPayload>(&payload_json) {
                Ok(RawPayload::Blob { hash, .. }) => {
                    normalised_json(&self.get_blob_secure(&hash)?)?
                }
                _ => continue,
            };
            tx.execute(
                "UPDATE raw_records SET native_json=NULL WHERE id=?1",
                [&raw_id],
            )?;
            rep.raw_records_sealed += 1;
            let events: Vec<(String, String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, payload_json, content_hash_hex FROM events
                     WHERE raw_record_id=?1 AND payload_sealed=0
                       AND payload_json NOT LIKE '%\"tombstoned\":true%'",
                )?;
                let rows = stmt.query_map([&raw_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                rows.collect::<Result<_, _>>()?
            };
            for (eid, payload, ehash) in events {
                let as_text = serde_json::from_str::<Value>(&payload)
                    .map(|v| v.to_string())
                    .unwrap_or(payload);
                let stub = if ehash == content_hash && as_text == raw_text {
                    RAW_POINTER_STUB.to_string()
                } else {
                    seal_json_text(&key, &as_text, Map::new())?
                };
                tx.execute(
                    "UPDATE events SET payload_json=?2, payload_sealed=1 WHERE id=?1",
                    params![eid, stub],
                )?;
                rep.events_sealed += 1;
                if !index_sealed {
                    rep.search_docs_removed +=
                        tx.execute("DELETE FROM search_fts WHERE event_id=?1", [&eid])? as u64;
                    tx.execute("DELETE FROM search_docs WHERE event_id=?1", [&eid])?;
                }
            }
            let tools: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, metadata_json FROM tool_executions
                     WHERE raw_record_id=?1 AND metadata_sealed=0",
                )?;
                let rows = stmt.query_map([&raw_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<_, _>>()?
            };
            for (tid, meta) in tools {
                let meta: Value = serde_json::from_str(&meta).unwrap_or(Value::Null);
                tx.execute(
                    "UPDATE tool_executions SET metadata_json=?2, metadata_sealed=1 WHERE id=?1",
                    params![tid, seal_tool_metadata(&key, &meta)?],
                )?;
                rep.tools_sealed += 1;
            }
        }
        tx.commit()?;
        // Push the zeroed pages into the main file and drop the old WAL.
        self.conn()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        self.invalidate_status_meta_cache();
        self.audit(
            "encryption_reencrypt",
            serde_json::json!({
                "blobs_encrypted": rep.blobs_encrypted,
                "raw_records_sealed": rep.raw_records_sealed,
                "events_sealed": rep.events_sealed,
                "tools_sealed": rep.tools_sealed,
            }),
        )?;
        Ok(rep)
    }

    /// A ciphertext stub for `plaintext`, reusing `existing_sealed` when it
    /// already opens to the same text: AES-GCM nonces are random, so a fresh
    /// seal would rewrite an unchanged row on every re-observation.
    pub(crate) fn reuse_or_seal(
        &self,
        key: &VaultKey,
        plaintext: &str,
        existing_sealed: Option<&str>,
        seal: impl FnOnce(&VaultKey) -> Result<String, StoreError>,
    ) -> Result<String, StoreError> {
        if let Some(old) = existing_sealed {
            if self.open_sealed(old, "").ok().as_deref() == Some(plaintext) {
                return Ok(old.to_string());
            }
        }
        seal(key)
    }
}

/// Look up the stored sealed value of an event, if sealed.
pub(crate) fn existing_sealed_event(
    tx: &rusqlite::Connection,
    event_id: &str,
) -> Result<Option<String>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT payload_json FROM events WHERE id=?1 AND payload_sealed=1",
            [event_id],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::testing::FakeKeychain;
    use crate::keys::KeyRing;
    use crate::test_support::Fixture;
    use serde_json::json;
    use tv_domain::canonical::CanonicalEntity;

    const MARKER: &str = "PLAINTEXT-MARKER-5c1e";
    const THRESHOLD: usize = 256;

    fn big_line(marker: &str) -> Value {
        json!({
            "type": "user",
            "message": {"role": "user", "content": format!("{marker} {}", "x".repeat(2048))},
        })
    }

    fn tool_meta(marker: &str) -> Value {
        json!({"type": "tool_result", "content": format!("output {marker}")})
    }

    fn external_key_source() -> (tempfile::TempDir, KeySource) {
        let keydir = tempfile::tempdir().unwrap();
        let path = keydir.path().join("vault.key");
        (keydir, KeySource::File { path })
    }

    #[test]
    fn encrypted_oversized_record_leaves_no_plaintext_in_sqlite() {
        let mut fx = Fixture::new();
        let (_keydir, source) = external_key_source();
        fx.v.enable_encryption(source).unwrap();
        let line = fx.line(&big_line(MARKER), Some(&tool_meta(MARKER)));
        fx.commit(&[&line], THRESHOLD, false).unwrap();
        fx.v.rebuild_derived().unwrap();

        assert_eq!(fx.db_contains(MARKER), Vec::<String>::new());
        let (payload, native): (String, Option<String>) =
            fx.v.conn()
                .query_row(
                    "SELECT payload_json, native_json FROM raw_records WHERE id=?1",
                    [&line.raw_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
        assert!(payload.contains("\"compression\":\"aes-gcm\""), "{payload}");
        assert_eq!(native, None);
        let blob = fs::read(
            fx.dir
                .path()
                .join("blobs")
                .join(&line.hash.hex[..2])
                .join(&line.hash.hex),
        )
        .unwrap();
        assert!(blob.starts_with(b"TV02"));
        assert!(!blob.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
    }

    #[test]
    fn verify_and_readers_open_sealed_rows_after_decrypt() {
        let mut fx = Fixture::new();
        let (_keydir, source) = external_key_source();
        fx.v.enable_encryption(source).unwrap();
        let line = fx.line(&big_line(MARKER), Some(&tool_meta(MARKER)));
        fx.commit(&[&line], THRESHOLD, false).unwrap();
        fx.v.rebuild_derived().unwrap();

        let rep = fx.v.verify().unwrap();
        assert!(rep.ok, "{:?}", rep.notes);
        assert_eq!(rep.sealed_payload_issues, 0);
        assert_eq!(rep.plaintext_blobs, 0);

        let (stored, sealed, hash): (String, i64, String) =
            fx.v.conn()
                .query_row(
                    "SELECT payload_json, payload_sealed, content_hash_hex FROM events WHERE id=?1",
                    [&line.event_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
        assert_eq!(sealed, 1);
        assert_eq!(
            stored, RAW_POINTER_STUB,
            "payload equal to the raw is a pointer"
        );
        let opened = fx.v.open_sealed(&stored, &hash).unwrap();
        assert_eq!(opened, big_line(MARKER).to_string());
        let tool: String =
            fx.v.conn()
                .query_row("SELECT metadata_json FROM tool_executions", [], |r| {
                    r.get(0)
                })
                .unwrap();
        assert!(tool.contains(&line.raw_id), "provenance ids stay readable");
        assert!(fx.v.open_sealed(&tool, "").unwrap().contains(MARKER));
        // Derived turns see the role inside the sealed payload; search does not
        // index it unless the operator opts in.
        let turns: i64 =
            fx.v.conn()
                .query_row("SELECT COUNT(*) FROM turns", [], |r| r.get(0))
                .unwrap();
        assert_eq!(turns, 1);
        fx.v.set_config(INDEX_SEALED_CONFIG, "true").unwrap();
        fx.v.rebuild_derived().unwrap();
        let docs: i64 =
            fx.v.conn()
                .query_row(
                    "SELECT COUNT(*) FROM search_docs WHERE event_id=?1 AND body_redacted LIKE ?2",
                    [&line.event_id, &format!("%{MARKER}%")],
                    |r| r.get(0),
                )
                .unwrap();
        assert_eq!(docs, 1, "opt-in indexes the redacted text");
        assert!(fx.v.verify().unwrap().ok);
    }

    /// A re-read that learns an event's time fills `occurred_at` on a sealed
    /// event too, whether its stub points at the raw or carries ciphertext.
    /// The stub is reused, so nothing else about the row changes.
    #[test]
    fn sealed_event_gets_a_backfilled_time() {
        let mut fx = Fixture::new();
        let (_keydir, source) = external_key_source();
        fx.v.enable_encryption(source).unwrap();
        let mut pointer = fx.line(&big_line(MARKER), None);
        let mut cipher = fx.line(&big_line("SECOND-MARKER"), None);
        // An event payload that is not the raw line is sealed as ciphertext.
        for em in &mut cipher.emissions {
            if let CanonicalEntity::Event(e) = &mut em.entity {
                e.payload = json!({"text": format!("SECOND-MARKER {}", "y".repeat(512))});
            }
        }
        fx.commit(&[&pointer, &cipher], THRESHOLD, false).unwrap();
        fn stored(v: &Vault, id: &str) -> (String, i64, Option<String>) {
            v.conn()
                .query_row(
                    "SELECT payload_json, payload_sealed, occurred_at FROM events WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap()
        }
        let before = [
            stored(&fx.v, &pointer.event_id),
            stored(&fx.v, &cipher.event_id),
        ];
        assert_eq!(before[0].0, RAW_POINTER_STUB);
        assert_ne!(before[1].0, RAW_POINTER_STUB);
        assert!(before
            .iter()
            .all(|(_, sealed, at)| *sealed == 1 && at.is_none()));

        let at = "2026-07-01T12:00:00Z";
        for line in [&mut pointer, &mut cipher] {
            for em in &mut line.emissions {
                if let CanonicalEntity::Event(e) = &mut em.entity {
                    e.occurred_at = Some(at.into());
                }
            }
        }
        fx.commit(&[&pointer, &cipher], THRESHOLD, false).unwrap();
        for (id, (stub, _, _)) in [&pointer.event_id, &cipher.event_id].iter().zip(&before) {
            let (now, sealed, occurred) = stored(&fx.v, id);
            assert_eq!(occurred.as_deref(), Some(at), "{id}");
            assert_eq!(sealed, 1, "{id}");
            assert_eq!(&now, stub, "{id}: the sealed stub was rewritten");
        }
        assert_eq!(fx.db_contains(MARKER), Vec::<String>::new());
        assert_eq!(fx.db_contains("SECOND-MARKER"), Vec::<String>::new());
        assert_eq!(
            fx.v.open_sealed(&before[0].0, &pointer.hash.hex).unwrap(),
            big_line(MARKER).to_string()
        );
        assert!(fx
            .v
            .open_sealed(&before[1].0, "")
            .unwrap()
            .contains("SECOND-MARKER"));
    }

    /// Deletion by provenance still finds sealed tool rows through the clear
    /// provenance ids, and removes the encrypted blob.
    #[test]
    fn delete_by_provenance_removes_sealed_rows_and_blob() {
        let mut fx = Fixture::new();
        let (_keydir, source) = external_key_source();
        fx.v.enable_encryption(source).unwrap();
        let line = fx.line(&big_line(MARKER), Some(&tool_meta(MARKER)));
        fx.commit(&[&line], THRESHOLD, false).unwrap();
        let plan = fx.v.delete_by_provenance(&line.raw_id, false).unwrap();
        assert_eq!(plan["tools_affected"], 1);
        assert_eq!(plan["deletion_state"], "completed", "{plan}");
        let count = |sql: &str| -> i64 { fx.v.conn().query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM tool_executions"), 0);
        assert_eq!(
            count("SELECT COUNT(*) FROM events WHERE payload_sealed=1"),
            0
        );
        assert_eq!(count("SELECT COUNT(*) FROM blobs"), 0);
        assert!(!fx
            .dir
            .path()
            .join("blobs")
            .join(&line.hash.hex[..2])
            .join(&line.hash.hex)
            .exists());
        fx.v.rebuild_derived().unwrap();
        assert!(fx.v.verify().unwrap().ok);
    }

    #[test]
    fn key_fingerprint_mismatch_fails_closed() {
        let mut fx = Fixture::new();
        fx.v.enable_encryption(KeySource::Vault).unwrap();
        let first = fx.line(&big_line(MARKER), None);
        fx.commit(&[&first], THRESHOLD, false).unwrap();

        // Swap in a different key, as a wrong TRACE_VAULT_KEY_FILE or a stray
        // keys/ directory would.
        let key_path = crate::keys::vault_key_path(fx.dir.path());
        fs::remove_file(&key_path).unwrap();
        crate::keys::write_new_key_file(&key_path, &VaultKey::generate()).unwrap();
        fx.v.keys.clear();

        let second = fx.line(&big_line("second"), None);
        let err = fx.commit(&[&second], THRESHOLD, false).unwrap_err();
        assert!(err.to_string().contains("encryption key mismatch"), "{err}");
        let raws: i64 =
            fx.v.conn()
                .query_row("SELECT COUNT(*) FROM raw_records", [], |r| r.get(0))
                .unwrap();
        assert_eq!(raws, 1, "nothing was written with the wrong key");
        let rep = fx.v.verify().unwrap();
        assert!(!rep.ok);
        assert!(rep
            .notes
            .iter()
            .any(|n| n.contains("encryption key mismatch")));
        assert!(!fx.v.encryption_status().unwrap().key_ok);
    }

    #[test]
    fn mixed_tv01_and_tv02_blobs_verify() {
        use aes_gcm::aead::{Aead, KeyInit};
        let mut fx = Fixture::new();
        let (keydir, source) = external_key_source();
        fx.v.enable_encryption(source).unwrap();
        let a = fx.line(&big_line("alpha"), None);
        let b = fx.line(&big_line("bravo"), None);
        fx.commit(&[&a, &b], THRESHOLD, false).unwrap();

        // Rewrite b's blob in the legacy TV01 envelope, as an older build wrote it.
        let key = VaultKey::parse(&fs::read(keydir.path().join("vault.key")).unwrap()).unwrap();
        let path = fx
            .dir
            .path()
            .join("blobs")
            .join(&b.hash.hex[..2])
            .join(&b.hash.hex);
        let pt = big_line("bravo").to_string();
        let cipher = aes_gcm::Aes256Gcm::new_from_slice(key.bytes()).unwrap();
        let nonce = [1u8; 12];
        let mut v1 = b"TV01".to_vec();
        v1.extend_from_slice(&nonce);
        v1.extend_from_slice(
            &cipher
                .encrypt(aes_gcm::Nonce::from_slice(&nonce), pt.as_bytes())
                .unwrap(),
        );
        fs::write(&path, v1).unwrap();

        let a_blob = fs::read(
            fx.dir
                .path()
                .join("blobs")
                .join(&a.hash.hex[..2])
                .join(&a.hash.hex),
        )
        .unwrap();
        assert!(a_blob.starts_with(b"TV02"));
        let rep = fx.v.verify().unwrap();
        assert!(rep.ok, "{:?}", rep.notes);
        assert_eq!(fx.v.open_sealed(RAW_POINTER_STUB, &b.hash.hex).unwrap(), pt);
    }

    #[test]
    fn legacy_vault_without_fingerprint_pins_the_key_that_opens_its_blobs() {
        let mut fx = Fixture::new();
        fx.v.enable_encryption(KeySource::Vault).unwrap();
        let a = fx.line(&big_line(MARKER), None);
        fx.commit(&[&a], THRESHOLD, false).unwrap();
        // A vault encrypted by an older build has no source and no pin.
        fx.v.conn()
            .execute(
                "DELETE FROM encryption_meta WHERE key IN ('key_fingerprint','key_source')",
                [],
            )
            .unwrap();
        fx.v.keys.clear();
        assert!(fx.v.verify().unwrap().ok);
        let pinned: Option<String> =
            fx.v.conn()
                .query_row(
                    "SELECT value FROM encryption_meta WHERE key='key_fingerprint'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .unwrap();
        assert!(pinned.is_some(), "first successful use pins the key");
    }

    #[test]
    fn keychain_source_through_injected_runner() {
        let fake = FakeKeychain::default();
        let mut fx = Fixture::new();
        fx.v.keys = KeyRing::with_runner(Box::new(fake.clone()));
        let rep =
            fx.v.enable_encryption(KeySource::Keychain {
                service: "trace-vault".into(),
                account: "unit-test".into(),
            })
            .unwrap();
        assert!(rep.key_created);
        assert!(
            !fx.dir.path().join("keys").exists(),
            "no key file in the vault"
        );
        let line = fx.line(&big_line(MARKER), None);
        fx.commit(&[&line], THRESHOLD, false).unwrap();
        assert!(fx.v.verify().unwrap().ok);
        assert_eq!(fx.db_contains(MARKER), Vec::<String>::new());
        let calls = fake.calls.lock().unwrap().clone();
        assert!(calls
            .iter()
            .all(|c| c[0] == "find-generic-password" || c[0] == "add-generic-password"));

        // The item is gone (another Mac, a reset keychain): fail closed.
        fx.v.keys = KeyRing::with_runner(Box::new(FakeKeychain::default()));
        let err =
            fx.v.open_sealed(RAW_POINTER_STUB, &line.hash.hex)
                .unwrap_err();
        assert!(err.to_string().contains("key is missing"), "{err}");
    }

    /// An existing vault with an in-vault key can move it out of the vault.
    #[test]
    fn move_key_out_of_the_vault_keeps_data_readable() {
        let mut fx = Fixture::new();
        fx.v.enable_encryption(KeySource::Vault).unwrap();
        let line = fx.line(&big_line(MARKER), None);
        fx.commit(&[&line], THRESHOLD, false).unwrap();
        let in_vault = crate::keys::vault_key_path(fx.dir.path());
        let fp = VaultKey::parse(&fs::read(&in_vault).unwrap())
            .unwrap()
            .fingerprint()
            .to_string();

        let (keydir, file) = external_key_source();
        let moved = fx.v.move_key(file.clone()).unwrap();
        assert!(moved.removed_in_vault_key);
        assert_eq!(moved.key_fingerprint, fp, "same key, new place");
        assert!(!in_vault.exists());
        assert!(fx.v.verify().unwrap().ok);
        assert!(fx
            .v
            .open_sealed(RAW_POINTER_STUB, &line.hash.hex)
            .unwrap()
            .contains(MARKER));

        // Then into the keychain; the file is left for the operator.
        let fake = FakeKeychain::default();
        fx.v.keys = KeyRing::with_runner(Box::new(fake.clone()));
        let chain = KeySource::Keychain {
            service: "trace-vault".into(),
            account: "moved".into(),
        };
        let moved = fx.v.move_key(chain.clone()).unwrap();
        assert!(!moved.removed_in_vault_key);
        assert!(keydir.path().join("vault.key").exists());
        assert!(fx.v.verify().unwrap().ok);
        assert_eq!(fx.v.encryption_status().unwrap().source, Some(chain));

        // A location that already holds another key is refused.
        let other = keydir.path().join("other.key");
        crate::keys::write_new_key_file(&other, &VaultKey::generate()).unwrap();
        let err = fx.v.move_key(KeySource::File { path: other }).unwrap_err();
        assert!(
            err.to_string().contains("already holds a different key"),
            "{err}"
        );
    }

    #[test]
    fn enabling_over_plaintext_blobs_verifies_and_reencrypt_seals_them() {
        let mut fx = Fixture::new();
        let a = fx.line(&big_line(MARKER), Some(&tool_meta(MARKER)));
        fx.commit(&[&a], THRESHOLD, false).unwrap();
        let (_keydir, source) = external_key_source();
        let enabled = fx.v.enable_encryption(source).unwrap();
        assert_eq!(enabled.plaintext_blobs, 1);
        // Same content again under encryption: the plaintext blob is reused,
        // and the new raw records its real (plaintext) encoding.
        let mut copy = fx.line(&big_line(MARKER), None);
        copy.emissions.clear();
        fx.commit(&[&copy], THRESHOLD, false).unwrap();
        let rep = fx.v.verify().unwrap();
        assert!(rep.ok, "{:?}", rep.notes);
        assert_eq!(rep.plaintext_blobs, 1);
        assert!(
            !fx.db_contains(MARKER).is_empty(),
            "pre-encryption copies remain"
        );

        let dry = fx.v.reencrypt(true).unwrap();
        assert_eq!((dry.blobs_encrypted, dry.raw_records_sealed), (1, 1));
        let done = fx.v.reencrypt(false).unwrap();
        assert_eq!(done.blobs_encrypted, 1);
        assert_eq!(done.events_sealed, 1);
        assert_eq!(done.tools_sealed, 1);
        fx.v.rebuild_derived().unwrap();
        assert_eq!(fx.db_contains(MARKER), Vec::<String>::new());
        let rep = fx.v.verify().unwrap();
        assert!(rep.ok, "{:?}", rep.notes);
        assert_eq!(rep.plaintext_blobs, 0);
        let st = fx.v.encryption_status().unwrap();
        assert_eq!((st.plaintext_blobs, st.unsealed_raw_records), (0, 0));
    }
}
