//! Encryption key sources, fingerprints, and the per-vault key cache.
//!
//! A vault with encryption enabled pins the fingerprint of its key in
//! `encryption_meta`. Every key load is checked against that pin, so a vault
//! can never be split across two keys: a mismatched key fails closed.

use crate::vault::StoreError;
use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Documented override: load the key from this file instead of the configured
/// source. The key must still match the vault's pinned fingerprint.
pub const KEY_FILE_ENV: &str = "TRACE_VAULT_KEY_FILE";
/// The only program used for the macOS keychain source. Invoked with an argv
/// vector, never through a shell.
pub const KEYCHAIN_PROGRAM: &str = "/usr/bin/security";
/// Default keychain service name for generated keys.
pub const DEFAULT_KEYCHAIN_SERVICE: &str = "trace-vault";
/// Domain separator for key fingerprints.
const FINGERPRINT_DOMAIN: &[u8] = b"trace-vault key fingerprint v1\0";

/// A 256-bit vault key and its fingerprint. `Debug` never prints the key.
#[derive(Clone)]
pub struct VaultKey {
    bytes: [u8; 32],
    fingerprint: String,
}

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultKey")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl VaultKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        let mut h = Sha256::new();
        h.update(FINGERPRINT_DOMAIN);
        h.update(bytes);
        let fingerprint = hex::encode(h.finalize());
        Self { bytes, fingerprint }
    }

    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        Self::from_bytes(bytes)
    }

    /// Parse key material: 32 raw bytes, 64 hex chars, or base64 of 32 bytes.
    pub fn parse(material: &[u8]) -> Result<Self, StoreError> {
        if material.len() == 32 {
            let mut k = [0u8; 32];
            k.copy_from_slice(material);
            return Ok(Self::from_bytes(k));
        }
        let s = std::str::from_utf8(material)
            .map_err(|_| {
                StoreError::Invalid("key material is neither UTF-8 nor 32 raw bytes".into())
            })?
            .trim();
        let decoded = hex::decode(s).ok().filter(|d| d.len() == 32).or_else(|| {
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, s)
                .ok()
                .filter(|d| d.len() == 32)
        });
        match decoded {
            Some(d) => {
                let mut k = [0u8; 32];
                k.copy_from_slice(&d);
                Ok(Self::from_bytes(k))
            }
            None => Err(StoreError::Invalid(
                "encryption key must be 32 raw bytes, 64 hex chars, or base64 of 32 bytes".into(),
            )),
        }
    }

    /// Hex SHA-256 over a domain separator and the key. Safe to display.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// First 8 bytes of the fingerprint; written into every TV02 blob header.
    pub fn key_id(&self) -> [u8; 8] {
        let mut id = [0u8; 8];
        // The fingerprint is always 64 lowercase hex chars.
        if let Ok(d) = hex::decode(&self.fingerprint[..16]) {
            id.copy_from_slice(&d);
        }
        id
    }

    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.bytes
    }

    /// Hex encoding, used when the key is written to a file or the keychain.
    pub(crate) fn to_hex(&self) -> String {
        hex::encode(self.bytes)
    }
}

/// Short, displayable form of a fingerprint or key id.
pub fn short_fingerprint(fp: &str) -> &str {
    &fp[..16.min(fp.len())]
}

/// Where the vault's key lives.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeySource {
    /// `$VAULT/keys/master.key`, stored beside the data it protects.
    Vault,
    /// A key file at an absolute path outside the vault.
    File { path: PathBuf },
    /// A macOS keychain generic password, read with `/usr/bin/security`.
    Keychain { service: String, account: String },
}

impl KeySource {
    pub fn label(&self) -> &'static str {
        match self {
            KeySource::Vault => "vault",
            KeySource::File { .. } => "file",
            KeySource::Keychain { .. } => "keychain",
        }
    }

    /// Human-readable location, without secrets.
    pub fn describe(&self, vault_root: &Path) -> String {
        match self {
            KeySource::Vault => vault_key_path(vault_root).display().to_string(),
            KeySource::File { path } => path.display().to_string(),
            KeySource::Keychain { service, account } => {
                format!("keychain service={service} account={account}")
            }
        }
    }
}

pub fn vault_key_path(vault_root: &Path) -> PathBuf {
    vault_root.join("keys").join("master.key")
}

/// Captured output of one external command.
#[derive(Debug, Clone, Default)]
pub struct CommandOutput {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs an external program with an argv vector (never a shell). Injectable so
/// tests never touch the real keychain.
pub trait CommandRunner {
    fn run(&self, program: &Path, args: &[&str]) -> std::io::Result<CommandOutput>;
}

/// Runs the real program with stdin closed.
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
        let out = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()?;
        Ok(CommandOutput {
            success: out.status.success(),
            code: out.status.code(),
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }
}

/// `find-generic-password` exit code when the item does not exist.
const KEYCHAIN_ITEM_NOT_FOUND: i32 = 44;

fn keychain_read(
    runner: &dyn CommandRunner,
    service: &str,
    account: &str,
) -> Result<Option<VaultKey>, StoreError> {
    let out = runner
        .run(
            Path::new(KEYCHAIN_PROGRAM),
            &["find-generic-password", "-s", service, "-a", account, "-w"],
        )
        .map_err(|e| {
            StoreError::Invalid(format!(
                "cannot run {KEYCHAIN_PROGRAM} for the keychain key source: {e}. The keychain source needs macOS."
            ))
        })?;
    if !out.success {
        if out.code == Some(KEYCHAIN_ITEM_NOT_FOUND) {
            return Ok(None);
        }
        return Err(StoreError::Invalid(format!(
            "keychain read failed (service={service} account={account}, exit {:?}). Unlock the login keychain and retry.",
            out.code
        )));
    }
    VaultKey::parse(&out.stdout).map(Some)
}

fn keychain_store(
    runner: &dyn CommandRunner,
    service: &str,
    account: &str,
    key: &VaultKey,
) -> Result<(), StoreError> {
    // `add-generic-password` without `-U` refuses to replace an existing item.
    let hex = key.to_hex();
    let out = runner
        .run(
            Path::new(KEYCHAIN_PROGRAM),
            &[
                "add-generic-password",
                "-s",
                service,
                "-a",
                account,
                "-l",
                "trace-vault encryption key",
                "-w",
                &hex,
            ],
        )
        .map_err(|e| {
            StoreError::Invalid(format!(
                "cannot run {KEYCHAIN_PROGRAM} for the keychain key source: {e}. The keychain source needs macOS."
            ))
        })?;
    if !out.success {
        return Err(StoreError::Invalid(format!(
            "keychain write failed (service={service} account={account}, exit {:?}). If the item already exists, pass --keychain-account with a new name or remove the old item.",
            out.code
        )));
    }
    Ok(())
}

/// Read a key file. `Ok(None)` when it does not exist.
fn read_key_file(path: &Path) -> Result<Option<VaultKey>, StoreError> {
    match fs::read(path) {
        Ok(bytes) => VaultKey::parse(&bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Invalid(format!(
            "cannot read key file {}: {e}",
            path.display()
        ))),
    }
}

/// Write a new key file with mode 0600. Refuses to overwrite.
pub(crate) fn write_new_key_file(path: &Path, key: &VaultKey) -> Result<(), StoreError> {
    if let Some(dir) = path.parent() {
        if !dir.exists() {
            fs::create_dir_all(dir)?;
            crate::security::restrict_owner_dir(dir);
        }
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            StoreError::Invalid(format!(
                "key file {} already exists; refusing to overwrite",
                path.display()
            ))
        } else {
            StoreError::Io(e)
        }
    })?;
    f.write_all(key.to_hex().as_bytes())?;
    f.sync_all()?;
    if let Some(dir) = path.parent() {
        crate::security::sync_dir(dir)?;
    }
    Ok(())
}

/// `encryption_meta` as a map.
pub(crate) fn read_meta(conn: &Connection) -> Result<BTreeMap<String, String>, StoreError> {
    let mut stmt = conn.prepare("SELECT key, value FROM encryption_meta")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (k, v) = row?;
        out.insert(k, v);
    }
    Ok(out)
}

pub(crate) fn encryption_enabled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM encryption_meta WHERE key='enabled'",
        [],
        |r| r.get::<_, String>(0),
    )
    .map(|v| v == "1")
    .unwrap_or(false)
}

/// The configured source. A vault enabled before key sources existed has no
/// `key_source` row and uses the in-vault key.
pub(crate) fn configured_source(meta: &BTreeMap<String, String>) -> Result<KeySource, StoreError> {
    match meta.get("key_source").map(String::as_str) {
        None | Some("vault") => Ok(KeySource::Vault),
        Some("file") => meta
            .get("key_file")
            .map(|p| KeySource::File {
                path: PathBuf::from(p),
            })
            .ok_or_else(|| {
                StoreError::Invalid("encryption_meta key_source=file without key_file".into())
            }),
        Some("keychain") => match (meta.get("keychain_service"), meta.get("keychain_account")) {
            (Some(s), Some(a)) => Ok(KeySource::Keychain {
                service: s.clone(),
                account: a.clone(),
            }),
            _ => Err(StoreError::Invalid(
                "encryption_meta key_source=keychain without service/account".into(),
            )),
        },
        Some(other) => Err(StoreError::Invalid(format!(
            "unknown encryption key source {other:?}; this vault needs a newer trace-vault"
        ))),
    }
}

/// Where the active key was loaded from on this run.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeyOrigin {
    Configured {
        source: KeySource,
    },
    /// `TRACE_VAULT_KEY_FILE` replaced the configured source for this process.
    EnvOverride {
        path: PathBuf,
    },
}

fn env_override() -> Option<PathBuf> {
    std::env::var_os(KEY_FILE_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Lazily loaded, fingerprint-checked key for one open vault. Kept small: it
/// lives inside every `Vault`.
pub struct KeyRing {
    runner: Box<dyn CommandRunner>,
    cached: RefCell<Option<Box<(VaultKey, KeyOrigin)>>>,
}

impl Default for KeyRing {
    fn default() -> Self {
        Self {
            runner: Box::new(SystemRunner),
            cached: RefCell::new(None),
        }
    }
}

impl KeyRing {
    #[cfg(test)]
    pub(crate) fn with_runner(runner: Box<dyn CommandRunner>) -> Self {
        Self {
            runner,
            cached: RefCell::new(None),
        }
    }

    pub(crate) fn runner(&self) -> &dyn CommandRunner {
        self.runner.as_ref()
    }

    pub(crate) fn clear(&self) {
        self.cached.replace(None);
    }

    /// Load key material from the override or `source` without any pin check.
    pub(crate) fn load_from(
        &self,
        vault_root: &Path,
        source: &KeySource,
    ) -> Result<(Option<VaultKey>, KeyOrigin), StoreError> {
        if let Some(path) = env_override() {
            let key = read_key_file(&path)?;
            return Ok((key, KeyOrigin::EnvOverride { path }));
        }
        let key = load_source(self.runner(), vault_root, source)?;
        Ok((
            key,
            KeyOrigin::Configured {
                source: source.clone(),
            },
        ))
    }

    /// The active key, or `None` when encryption is not enabled. Fails closed
    /// when encryption is enabled and the key is missing or does not match the
    /// pinned fingerprint.
    pub(crate) fn active_key(
        &self,
        conn: &Connection,
        vault_root: &Path,
    ) -> Result<Option<VaultKey>, StoreError> {
        if let Some(cached) = self.cached.borrow().as_ref() {
            return Ok(Some(cached.0.clone()));
        }
        let meta = read_meta(conn)?;
        if meta.get("enabled").map(String::as_str) != Some("1") {
            return Ok(None);
        }
        let source = configured_source(&meta)?;
        let (key, origin) = self.load_from(vault_root, &source)?;
        let where_ = match &origin {
            KeyOrigin::EnvOverride { path } => format!("{KEY_FILE_ENV}={}", path.display()),
            KeyOrigin::Configured { source } => source.describe(vault_root),
        };
        let Some(key) = key else {
            return Err(StoreError::Invalid(format!(
                "encryption is enabled but the key is missing ({where_}). Restore the key from your key backup, or point {KEY_FILE_ENV} at it."
            )));
        };
        match meta.get("key_fingerprint") {
            Some(pinned) if pinned != key.fingerprint() => {
                return Err(StoreError::Invalid(format!(
                    "encryption key mismatch: the key at {where_} has fingerprint {} but this vault is pinned to {}. Use the vault's own key; trace-vault will not mix keys in one vault.",
                    short_fingerprint(key.fingerprint()),
                    short_fingerprint(pinned)
                )));
            }
            Some(_) => {}
            None => pin_legacy_fingerprint(conn, vault_root, &key, &where_)?,
        }
        self.cached.replace(Some(Box::new((key.clone(), origin))));
        Ok(Some(key))
    }

    /// Like [`Self::active_key`] but an error when encryption is disabled.
    pub(crate) fn require_key(
        &self,
        conn: &Connection,
        vault_root: &Path,
    ) -> Result<VaultKey, StoreError> {
        self.active_key(conn, vault_root)?.ok_or_else(|| {
            StoreError::Invalid(
                "encryption is not enabled for this vault; run `trace-vault encrypt-key` first"
                    .into(),
            )
        })
    }

    pub(crate) fn origin(&self) -> Option<KeyOrigin> {
        self.cached.borrow().as_ref().map(|c| c.1.clone())
    }
}

/// A vault encrypted before fingerprints were recorded: accept the key only if
/// it opens an existing encrypted blob, then pin it (best effort: a read-only
/// connection cannot write, and the check still ran).
fn pin_legacy_fingerprint(
    conn: &Connection,
    vault_root: &Path,
    key: &VaultKey,
    where_: &str,
) -> Result<(), StoreError> {
    let sample: Option<String> = conn
        .query_row(
            "SELECT path FROM blobs WHERE compression='aes-gcm' ORDER BY hash_hex LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(rel) = sample {
        if let Ok(on_disk) = fs::read(vault_root.join("blobs").join(&rel)) {
            if crate::security::decrypt_blob(key, &on_disk).is_err() {
                return Err(StoreError::Invalid(format!(
                    "encryption key mismatch: the key at {where_} does not decrypt this vault's existing blobs. Use the key the vault was encrypted with."
                )));
            }
        }
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO encryption_meta(key, value) VALUES ('key_fingerprint', ?1)",
        params![key.fingerprint()],
    );
    Ok(())
}

/// Persist a source and its fingerprint pin.
pub(crate) fn write_source_meta(
    conn: &Connection,
    source: &KeySource,
    key: &VaultKey,
) -> Result<(), StoreError> {
    let put = |k: &str, v: &str| -> Result<(), StoreError> {
        conn.execute(
            "INSERT OR REPLACE INTO encryption_meta(key, value) VALUES (?1, ?2)",
            params![k, v],
        )?;
        Ok(())
    };
    conn.execute(
        "DELETE FROM encryption_meta WHERE key IN ('key_file','keychain_service','keychain_account')",
        [],
    )?;
    put("key_source", source.label())?;
    match source {
        KeySource::Vault => {}
        KeySource::File { path } => put("key_file", &path.display().to_string())?,
        KeySource::Keychain { service, account } => {
            put("keychain_service", service)?;
            put("keychain_account", account)?;
        }
    }
    put("key_fingerprint", key.fingerprint())?;
    Ok(())
}

/// Key material at `source`, ignoring the environment override.
fn load_source(
    runner: &dyn CommandRunner,
    vault_root: &Path,
    source: &KeySource,
) -> Result<Option<VaultKey>, StoreError> {
    match source {
        KeySource::Vault => read_key_file(&vault_key_path(vault_root)),
        KeySource::File { path } => read_key_file(path),
        KeySource::Keychain { service, account } => keychain_read(runner, service, account),
    }
}

/// Write `key` to a source that holds no key yet.
fn store_at(
    runner: &dyn CommandRunner,
    vault_root: &Path,
    source: &KeySource,
    key: &VaultKey,
) -> Result<(), StoreError> {
    match source {
        KeySource::Vault => write_new_key_file(&vault_key_path(vault_root), key),
        KeySource::File { path } => write_new_key_file(path, key),
        KeySource::Keychain { service, account } => keychain_store(runner, service, account, key),
    }
}

/// Obtain the key for a new source: reuse existing material at the location,
/// or generate and store a fresh key. Returns the key and whether it was new.
pub(crate) fn provision(
    runner: &dyn CommandRunner,
    vault_root: &Path,
    source: &KeySource,
) -> Result<(VaultKey, bool), StoreError> {
    if let KeySource::File { path } = source {
        check_external_key_path(vault_root, path)?;
    }
    if let Some(k) = load_source(runner, vault_root, source)? {
        return Ok((k, false));
    }
    let key = VaultKey::generate();
    store_at(runner, vault_root, source, &key)?;
    Ok((key, true))
}

/// Put an existing `key` at `source` and read it back. A source that already
/// holds a different key is refused, never overwritten.
pub(crate) fn place(
    runner: &dyn CommandRunner,
    vault_root: &Path,
    source: &KeySource,
    key: &VaultKey,
) -> Result<(), StoreError> {
    if let KeySource::File { path } = source {
        check_external_key_path(vault_root, path)?;
    }
    match load_source(runner, vault_root, source)? {
        Some(existing) if existing.fingerprint() != key.fingerprint() => {
            return Err(StoreError::Invalid(format!(
                "{} already holds a different key ({}); choose another location",
                source.describe(vault_root),
                short_fingerprint(existing.fingerprint())
            )));
        }
        Some(_) => return Ok(()),
        None => store_at(runner, vault_root, source, key)?,
    }
    match load_source(runner, vault_root, source)? {
        Some(back) if back.fingerprint() == key.fingerprint() => Ok(()),
        _ => Err(StoreError::Invalid(format!(
            "the key written to {} did not read back; the vault still uses its old key source",
            source.describe(vault_root)
        ))),
    }
}

/// An external key file must be absolute and must not sit inside the vault.
fn check_external_key_path(vault_root: &Path, path: &Path) -> Result<(), StoreError> {
    if !path.is_absolute() {
        return Err(StoreError::Invalid(format!(
            "--key-file must be an absolute path (got {})",
            path.display()
        )));
    }
    let root = fs::canonicalize(vault_root).unwrap_or_else(|_| vault_root.to_path_buf());
    // Canonicalize the nearest existing ancestor so a not-yet-created file is
    // still checked through symlinks.
    let mut probe = path.to_path_buf();
    let mut tail = Vec::new();
    while !probe.exists() {
        match (probe.file_name().map(|n| n.to_os_string()), probe.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                probe = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut resolved = fs::canonicalize(&probe).unwrap_or(probe);
    for name in tail.into_iter().rev() {
        resolved.push(name);
    }
    if resolved.starts_with(&root) {
        return Err(StoreError::Invalid(format!(
            "--key-file {} is inside the vault; an external key must live outside {}",
            path.display(),
            vault_root.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// In-memory stand-in for `/usr/bin/security`.
    #[derive(Clone, Default)]
    pub(crate) struct FakeKeychain {
        pub items: Arc<Mutex<BTreeMap<(String, String), String>>>,
        pub calls: Arc<Mutex<Vec<Vec<String>>>>,
    }

    impl CommandRunner for FakeKeychain {
        fn run(&self, program: &Path, args: &[&str]) -> std::io::Result<CommandOutput> {
            assert_eq!(program, Path::new(KEYCHAIN_PROGRAM));
            self.calls
                .lock()
                .unwrap()
                .push(args.iter().map(|s| s.to_string()).collect());
            let arg = |flag: &str| {
                args.iter()
                    .position(|a| *a == flag)
                    .and_then(|i| args.get(i + 1))
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            };
            let id = (arg("-s"), arg("-a"));
            let mut items = self.items.lock().unwrap();
            match args.first().copied() {
                Some("find-generic-password") => Ok(match items.get(&id) {
                    Some(pw) => CommandOutput {
                        success: true,
                        code: Some(0),
                        stdout: format!("{pw}\n").into_bytes(),
                        stderr: vec![],
                    },
                    None => CommandOutput {
                        success: false,
                        code: Some(KEYCHAIN_ITEM_NOT_FOUND),
                        ..Default::default()
                    },
                }),
                Some("add-generic-password") => {
                    if items.contains_key(&id) {
                        return Ok(CommandOutput {
                            success: false,
                            code: Some(45),
                            ..Default::default()
                        });
                    }
                    items.insert(id, arg("-w"));
                    Ok(CommandOutput {
                        success: true,
                        code: Some(0),
                        ..Default::default()
                    })
                }
                other => panic!("unexpected security subcommand {other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::FakeKeychain;
    use super::*;

    #[test]
    fn parse_accepts_raw_hex_and_base64() {
        let raw = [9u8; 32];
        let a = VaultKey::parse(&raw).unwrap();
        let b = VaultKey::parse(hex::encode(raw).as_bytes()).unwrap();
        let c = VaultKey::parse(
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, raw).as_bytes(),
        )
        .unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_eq!(a.fingerprint(), c.fingerprint());
        assert!(VaultKey::parse(b"short").is_err());
        assert_ne!(
            a.fingerprint(),
            hex::encode(Sha256::digest(raw)),
            "fingerprint is domain-separated from a bare key hash"
        );
        assert!(!format!("{a:?}").contains(&hex::encode(raw)));
    }

    #[test]
    fn keychain_provision_reads_back_through_argv_only() {
        let fake = FakeKeychain::default();
        let dir = tempfile::tempdir().unwrap();
        let src = KeySource::Keychain {
            service: "svc".into(),
            account: "acct".into(),
        };
        let (k1, created) = provision(&fake, dir.path(), &src).unwrap();
        assert!(created);
        let (k2, created2) = provision(&fake, dir.path(), &src).unwrap();
        assert!(!created2, "an existing item is reused, never replaced");
        assert_eq!(k1.fingerprint(), k2.fingerprint());
        let calls = fake.calls.lock().unwrap();
        assert!(calls
            .iter()
            .all(|c| !c.iter().any(|a| a.contains(' ') && a.starts_with("sh"))));
        assert_eq!(calls[0][0], "find-generic-password");
        assert_eq!(calls[1][0], "add-generic-password");
    }

    #[test]
    fn external_key_file_must_be_absolute_and_outside_vault() {
        let vault = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let err = check_external_key_path(vault.path(), Path::new("rel/key")).unwrap_err();
        assert!(err.to_string().contains("absolute"));
        let inside = vault.path().join("keys").join("x.key");
        let err = check_external_key_path(vault.path(), &inside).unwrap_err();
        assert!(err.to_string().contains("inside the vault"));
        check_external_key_path(vault.path(), &outside.path().join("k")).unwrap();
    }
}
