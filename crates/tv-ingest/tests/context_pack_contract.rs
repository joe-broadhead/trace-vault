//! The Context Pack contract, end to end.
//!
//! - Packs built from real fixture ingestion validate against
//!   `docs/contracts/context-pack.v1.schema.json`, and every property they
//!   carry is declared there.
//! - The committed golden pack (`docs/contracts/fixtures/context-pack.v1.golden.json`)
//!   is rebuilt from `docs/contracts/fixtures/sources/` and must match byte
//!   for byte. After a deliberate contract change, regenerate it with:
//!
//!   ```sh
//!   UPDATE_GOLDEN=1 cargo test -p tv-ingest --test context_pack_contract
//!   ```

use regex::Regex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tempfile::tempdir;
use tv_adapters::providers::common::set_first_user_seen;
use tv_adapters::{AdapterContext, JsonlLine};
use tv_domain::context_pack::{
    ContextPack, ContextPackSpec, ElisionKind, NativeSessionRef, PackRedaction, TurnRole, TurnTrust,
};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_ingest::jsonl::{JsonlItem, JsonlReader};
use tv_ingest::{ingest, IngestConfig};
use tv_store::Vault;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn schema() -> Value {
    let path = repo().join("docs/contracts/context-pack.v1.schema.json");
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

// ---------------------------------------------------------------------------
// Minimal JSON Schema validator: the keywords this schema uses, nothing more.
// An unknown keyword is an error, so a schema edit cannot silently weaken the
// check. `strict` also rejects properties the schema does not declare: the
// published schema is open for consumers, but the producer must document
// every property it emits.
// ---------------------------------------------------------------------------

struct Validator<'a> {
    root: &'a Value,
    strict: bool,
}

const ANNOTATIONS: &[&str] = &[
    "$schema",
    "$id",
    "$comment",
    "$defs",
    "title",
    "description",
    "examples",
    "default",
];

impl Validator<'_> {
    fn check(&self, inst: &Value) -> Vec<String> {
        let mut errs = Vec::new();
        self.validate(self.root, inst, "$", &mut errs);
        errs
    }

    fn validate(&self, schema: &Value, inst: &Value, at: &str, errs: &mut Vec<String>) {
        let Some(obj) = schema.as_object() else {
            errs.push(format!("{at}: schema is not an object"));
            return;
        };
        for (kw, arg) in obj {
            match kw.as_str() {
                k if ANNOTATIONS.contains(&k) => {}
                "$ref" => {
                    let target = arg
                        .as_str()
                        .and_then(|r| r.strip_prefix('#'))
                        .and_then(|p| self.root.pointer(p));
                    match target {
                        Some(t) => self.validate(t, inst, at, errs),
                        None => errs.push(format!("{at}: unresolved $ref {arg}")),
                    }
                }
                "type" => {
                    let types: Vec<&str> = match arg {
                        Value::String(s) => vec![s.as_str()],
                        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
                        _ => vec![],
                    };
                    if !types.iter().any(|t| type_matches(t, inst)) {
                        errs.push(format!("{at}: expected type {types:?}, got {inst}"));
                    }
                }
                "const" => {
                    if inst != arg {
                        errs.push(format!("{at}: expected const {arg}, got {inst}"));
                    }
                }
                "enum" => {
                    if !arg.as_array().is_some_and(|a| a.contains(inst)) {
                        errs.push(format!("{at}: {inst} not in enum {arg}"));
                    }
                }
                "required" => {
                    if let Some(o) = inst.as_object() {
                        for key in arg.as_array().into_iter().flatten() {
                            let key = key.as_str().unwrap_or_default();
                            if !o.contains_key(key) {
                                errs.push(format!("{at}: missing required `{key}`"));
                            }
                        }
                    }
                }
                "properties" => {
                    if let (Some(o), Some(props)) = (inst.as_object(), arg.as_object()) {
                        for (key, value) in o {
                            match props.get(key) {
                                Some(sub) => {
                                    self.validate(sub, value, &format!("{at}.{key}"), errs)
                                }
                                None => match obj.get("additionalProperties") {
                                    Some(Value::Bool(false)) => {
                                        errs.push(format!("{at}: property `{key}` not allowed"))
                                    }
                                    Some(sub @ Value::Object(_)) => {
                                        self.validate(sub, value, &format!("{at}.{key}"), errs)
                                    }
                                    _ if self.strict => errs.push(format!(
                                        "{at}: property `{key}` is not declared in the schema"
                                    )),
                                    _ => {}
                                },
                            }
                        }
                    }
                }
                "additionalProperties" => {
                    if !obj.contains_key("properties") {
                        errs.push(format!("{at}: additionalProperties without properties"));
                    }
                }
                "items" => {
                    if let Some(a) = inst.as_array() {
                        for (i, item) in a.iter().enumerate() {
                            self.validate(arg, item, &format!("{at}[{i}]"), errs);
                        }
                    }
                }
                "minItems" | "maxItems" => {
                    if let (Some(a), Some(n)) = (inst.as_array(), arg.as_u64()) {
                        let ok = if kw == "minItems" {
                            a.len() as u64 >= n
                        } else {
                            a.len() as u64 <= n
                        };
                        if !ok {
                            errs.push(format!("{at}: {kw} {n}, got {}", a.len()));
                        }
                    }
                }
                "minimum" => {
                    if let (Some(x), Some(min)) = (inst.as_f64(), arg.as_f64()) {
                        if x < min {
                            errs.push(format!("{at}: {x} below minimum {min}"));
                        }
                    }
                }
                "minLength" => {
                    if let (Some(s), Some(n)) = (inst.as_str(), arg.as_u64()) {
                        if (s.chars().count() as u64) < n {
                            errs.push(format!("{at}: shorter than {n}"));
                        }
                    }
                }
                "pattern" => {
                    if let Some(s) = inst.as_str() {
                        let re = Regex::new(arg.as_str().unwrap_or_default()).unwrap();
                        if !re.is_match(s) {
                            errs.push(format!("{at}: {s:?} does not match {arg}"));
                        }
                    }
                }
                "format" => {
                    if let Some(s) = inst.as_str() {
                        if arg != "date-time" {
                            errs.push(format!("{at}: unsupported format {arg}"));
                        } else if !rfc3339().is_match(s) {
                            errs.push(format!("{at}: {s:?} is not an RFC 3339 date-time"));
                        }
                    }
                }
                other => errs.push(format!("{at}: unsupported schema keyword `{other}`")),
            }
        }
    }
}

fn type_matches(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => false,
    }
}

fn rfc3339() -> Regex {
    Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$").unwrap()
}

/// Schema-valid, every property declared, hashes verified on the raw JSON,
/// and an exact token estimate.
fn assert_contract(pack: &ContextPack, what: &str) {
    let schema = schema();
    let raw = serde_json::to_value(pack).unwrap();
    let errs = Validator {
        root: &schema,
        strict: true,
    }
    .check(&raw);
    assert!(
        errs.is_empty(),
        "{what}: schema errors:\n{}",
        errs.join("\n")
    );
    assert!(ContextPack::verify_json(&raw), "{what}: integrity");
    // The schema documents `open_todos` as reserved and always empty in v1.
    let todos = &schema["$defs"]["working_state"]["properties"]["open_todos"];
    assert!(
        todos["description"]
            .as_str()
            .is_some_and(|d| d.starts_with("Reserved")),
        "{todos}"
    );
    assert!(
        pack.working_state
            .as_ref()
            .is_none_or(|w| w.open_todos.is_empty()),
        "{what}: open_todos is reserved"
    );
    let compact = serde_json::to_vec(pack).unwrap().len();
    let canonical = tv_domain::encoding::canonical_json_bytes(&raw)
        .unwrap()
        .len();
    assert_eq!(compact, canonical, "{what}: canonical length");
    assert_eq!(
        pack.budget.token_estimate,
        compact.div_ceil(4),
        "{what}: token_estimate must be ceil(serialized bytes / 4)"
    );
}

#[test]
fn validator_rejects_what_the_schema_forbids() {
    let schema = schema();
    let v = Validator {
        root: &schema,
        strict: true,
    };
    let mut pack = ContextPack::new_empty("2026-01-01T00:00:00.000Z");
    pack.seal().unwrap();
    let good = serde_json::to_value(&pack).unwrap();
    assert!(v.check(&good).is_empty(), "{:?}", v.check(&good));

    type Mutation = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(&str, Mutation)> = vec![
        (
            "missing",
            Box::new(|p| drop(p.as_object_mut().unwrap().remove("turns"))),
        ),
        ("version", Box::new(|p| p["pack_version"] = json!("2"))),
        ("pack_id", Box::new(|p| p["pack_id"] = json!("cp_XYZ"))),
        ("date", Box::new(|p| p["generated_at"] = json!("yesterday"))),
        (
            "trust",
            Box::new(|p| p["turns"] = json!([{"role": "user", "text": "x", "trust": "root"}])),
        ),
        (
            "type",
            Box::new(|p| p["budget"]["token_estimate"] = json!(-1)),
        ),
        ("undeclared", Box::new(|p| p["surprise"] = json!(true))),
    ];
    for (name, mutate) in cases {
        let mut bad = good.clone();
        mutate(&mut bad);
        assert!(!v.check(&bad).is_empty(), "validator accepted case {name}");
    }
    // Consumers validate leniently: an undeclared property is fine there.
    let mut newer = good.clone();
    newer["surprise"] = json!(true);
    let lenient = Validator {
        root: &schema,
        strict: false,
    };
    assert!(lenient.check(&newer).is_empty());
}

#[test]
fn schema_is_open_for_additive_fields() {
    fn walk(v: &Value, at: &str, bad: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if o.get("additionalProperties") == Some(&Value::Bool(false)) {
                    bad.push(at.to_string());
                }
                for (k, child) in o {
                    walk(child, &format!("{at}/{k}"), bad);
                }
            }
            Value::Array(a) => {
                for (i, child) in a.iter().enumerate() {
                    walk(child, &format!("{at}/{i}"), bad);
                }
            }
            _ => {}
        }
    }
    let mut bad = Vec::new();
    walk(&schema(), "", &mut bad);
    assert!(
        bad.is_empty(),
        "additive v1 fields must not break consumers that validate: {bad:?}"
    );
}

// ---------------------------------------------------------------------------
// Packs from the conformance fixtures.
// ---------------------------------------------------------------------------

fn fixture_vault() -> (tempfile::TempDir, Vault) {
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let root = std::fs::canonicalize(repo().join("fixtures")).unwrap();
    ingest(
        &mut v,
        &IngestConfig {
            roots: vec![root],
            ..Default::default()
        },
    )
    .expect("ingest fixtures");
    v.rebuild_derived().expect("rebuild derived");
    (dir, v)
}

#[test]
fn fixture_packs_conform_to_the_schema() {
    let (_dir, v) = fixture_vault();
    let mut stmt = v
        .conn()
        .prepare(
            "SELECT provider, native_session_id FROM sessions
             WHERE native_session_id IS NOT NULL ORDER BY id",
        )
        .unwrap();
    let origins: Vec<NativeSessionRef> = stmt
        .query_map([], |r| {
            Ok(NativeSessionRef {
                provider: r.get(0)?,
                native_session_id: r.get(1)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        origins.len() >= 5,
        "expected sessions from several providers"
    );
    let mut checked = 0;
    for origin in &origins {
        let base = ContextPackSpec {
            native_sessions: vec![origin.clone()],
            logical_session_id: Some("ls_contract".into()),
            ..Default::default()
        };
        let variants = [
            base.clone(),
            ContextPackSpec {
                include_tool_output: true,
                ..base.clone()
            },
            ContextPackSpec {
                redaction: PackRedaction::Strict,
                ..base.clone()
            },
            ContextPackSpec {
                redaction: PackRedaction::None,
                include_file_effects: false,
                ..base.clone()
            },
            ContextPackSpec {
                budget_tokens: 1,
                ..base.clone()
            },
            ContextPackSpec {
                max_pack_bytes: 700,
                ..base.clone()
            },
        ];
        for spec in variants {
            let pack = v.build_context_pack(&spec).unwrap();
            assert_contract(
                &pack,
                &format!("{}:{}", origin.provider, origin.native_session_id),
            );
            checked += 1;
        }
    }
    // Every origin at once, plus one that does not exist.
    let mut all = origins.clone();
    all.push(NativeSessionRef {
        provider: "pi".into(),
        native_session_id: "does-not-exist".into(),
    });
    let pack = v
        .build_context_pack(&ContextPackSpec {
            native_sessions: all,
            ..Default::default()
        })
        .unwrap();
    assert_contract(&pack, "all origins");
    assert!(checked > 0);
}

// ---------------------------------------------------------------------------
// The golden pack.
// ---------------------------------------------------------------------------

const GOLDEN_GENERATED_AT: &str = "2026-07-01T12:00:00.000Z";

fn golden_path() -> PathBuf {
    repo().join("docs/contracts/fixtures/context-pack.v1.golden.json")
}

/// Ingest the golden sources through the real adapters, with fixed
/// installation and source identities, so every id in the pack is the same
/// on every machine.
fn golden_vault() -> (tempfile::TempDir, Vault) {
    // Every golden vault reads the same source keys, and the first-message
    // handoff flag is per source key for the whole process. Tests run in
    // parallel, so one vault's read must not consume another's first message.
    static GOLDEN: Mutex<()> = Mutex::new(());
    let _serial = GOLDEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = tempdir().unwrap();
    let mut v = Vault::init(dir.path()).unwrap();
    let mut inst = tv_domain::source::make_installation(Vec::new());
    inst.id = "inst_golden".into();
    v.upsert_installation(&inst).unwrap();
    let sources = repo().join("docs/contracts/fixtures/sources");
    for (provider, file) in [
        ("claude-code", "claude-code.jsonl"),
        ("codex", "codex.jsonl"),
    ] {
        ingest_golden_source(&mut v, &inst.id, provider, &sources.join(file), file);
    }
    v.rebuild_derived().unwrap();
    (dir, v)
}

fn ingest_golden_source(v: &mut Vault, inst: &str, provider: &str, path: &Path, file: &str) {
    let src = SourceObject {
        id: format!("src_golden_{provider}"),
        installation_id: inst.into(),
        provider: provider.into(),
        kind: SourceKind::JsonlFile,
        path: PathBuf::from(format!("/golden/{file}")),
        portable_path: format!("golden/{file}"),
        schema_fingerprint: None,
        generation: 1,
        size_bytes: None,
        mtime_ms: None,
    };
    v.upsert_source(&src).unwrap();
    let run = v.begin_run("{}").unwrap();
    let adapter = tv_adapters::registry::get(provider).unwrap();
    let ctx = AdapterContext {
        installation_id: inst.into(),
        source: src.clone(),
        ingest_run_id: run.clone(),
        parser_version: adapter.parser_version().into(),
        read_path: path.to_path_buf(),
    };
    // A read from byte 0 starts before the first user message, as the
    // pipeline sets it.
    set_first_user_seen(&format!("{}:{}", src.id, src.path.display()), false);
    let mut reader = JsonlReader::open(path, &SourceCursor::start(), 1 << 20).unwrap();
    let (mut records, mut emissions) = (Vec::new(), Vec::new());
    while let Some(item) = reader.next_item().unwrap() {
        let JsonlItem::Record(rec) = item else {
            panic!("golden line in {file} is over the record limit");
        };
        let line = JsonlLine {
            byte_start: rec.byte_start,
            byte_end: rec.byte_end,
            line_bytes: rec.line_bytes,
            content_hash: rec.content_hash,
        };
        let (raw, ems) = adapter.normalize_jsonl(&ctx, &line).unwrap();
        records.push(raw);
        emissions.extend(ems);
    }
    let after = SourceCursor {
        position: reader.position().to_string(),
        generation: 1,
        content_fingerprint: None,
    };
    v.commit_batch_with_opts(
        &run,
        &src.id,
        0,
        &SourceCursor::start(),
        &after,
        &records,
        &emissions,
        64 * 1024,
        false,
    )
    .unwrap();
}

/// The handoff the golden pack describes: continue from the Codex session
/// (primary), with the earlier Claude Code session as context, and one
/// requested origin that was never ingested.
fn golden_spec() -> ContextPackSpec {
    ContextPackSpec {
        native_sessions: vec![
            NativeSessionRef {
                provider: "codex".into(),
                native_session_id: "golden-codex-1".into(),
            },
            NativeSessionRef {
                provider: "claude-code".into(),
                native_session_id: "golden-claude-1".into(),
            },
            NativeSessionRef {
                provider: "pi".into(),
                native_session_id: "golden-never-ingested".into(),
            },
        ],
        logical_session_id: Some("ls_golden".into()),
        // Small enough that the oldest sibling turns are budgeted out.
        budget_tokens: 800,
        ..Default::default()
    }
}

fn golden_pack() -> ContextPack {
    let (_dir, v) = golden_vault();
    let mut pack = v.build_context_pack(&golden_spec()).unwrap();
    // `generated_at` is fixed width and outside `pack_id`; pin it so the
    // file is byte-stable, then re-seal `integrity`.
    pack.generated_at = GOLDEN_GENERATED_AT.into();
    pack.seal().unwrap();
    pack
}

#[test]
fn golden_pack_is_current() {
    let pack = golden_pack();
    assert_contract(&pack, "golden");
    let rendered = format!("{}\n", serde_json::to_string_pretty(&pack).unwrap());
    let path = golden_path();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &rendered).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == rendered,
        "{} is stale. If the change is deliberate, regenerate it with\n  \
         UPDATE_GOLDEN=1 cargo test -p tv-ingest --test context_pack_contract\n\
         and review the diff.\n--- built ---\n{rendered}",
        path.display()
    );
    // The committed file stands on its own for consumers.
    let raw: Value = serde_json::from_str(&committed).unwrap();
    assert!(ContextPack::verify_json(&raw), "golden integrity");
}

/// The golden pack's ids hash its sources' bytes, so a checkout that turns
/// LF into CRLF (`core.autocrlf` on Windows) changes every id.
/// `.gitattributes` pins LF; this names the cause if that ever stops holding.
#[test]
fn golden_inputs_are_checked_out_with_lf() {
    let sources = repo().join("docs/contracts/fixtures/sources");
    let mut files = vec![golden_path()];
    for entry in std::fs::read_dir(&sources).unwrap() {
        files.push(entry.unwrap().path());
    }
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !bytes.contains(&b'\r'),
            "{} has CRLF line endings; check it out with LF (see .gitattributes)",
            path.display()
        );
    }
}

#[test]
fn golden_pack_is_deterministic_across_vaults() {
    assert_eq!(golden_pack(), golden_pack());
}

// ---------------------------------------------------------------------------
// Behaviour the golden pack pins, asserted directly.
// ---------------------------------------------------------------------------

fn turn_session(v: &Vault, event_id: &str) -> String {
    v.conn()
        .query_row(
            "SELECT s.native_session_id FROM events e JOIN sessions s ON s.id = e.session_id
             WHERE e.id = ?1",
            [event_id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn harness_injected_user_text_is_not_labelled_user() {
    let (_dir, v) = golden_vault();
    let pack = v
        .build_context_pack(&ContextPackSpec {
            budget_tokens: 1_000_000,
            ..golden_spec()
        })
        .unwrap();
    let trust_of = |needle: &str| {
        pack.turns
            .iter()
            .find(|t| t.text.contains(needle))
            .unwrap_or_else(|| panic!("no turn with {needle:?}: {:#?}", pack.turns))
            .trust
    };
    for injected in [
        "<user_instructions>",
        "<environment_context>",
        "Caveat: The messages below",
        "<command-name>/status",
        "[trace-vault:handoff v1",
    ] {
        assert_eq!(trust_of(injected), TurnTrust::HarnessInjected, "{injected}");
    }
    assert_eq!(trust_of("Rename load()"), TurnTrust::User);
    assert_eq!(trust_of("Where is the config loaded?"), TurnTrust::User);
    assert_eq!(trust_of("Renamed load()"), TurnTrust::Model);
    assert!(pack
        .turns
        .iter()
        .filter(|t| t.trust == TurnTrust::HarnessInjected)
        .all(|t| t.role == TurnRole::User));
}

#[test]
fn unresolved_origin_selectors_are_recorded() {
    let (_dir, v) = golden_vault();
    let pack = v.build_context_pack(&golden_spec()).unwrap();
    assert_eq!(pack.origin.segments.len(), 2);
    let missing: Vec<_> = pack
        .budget
        .elided
        .iter()
        .filter(|e| e.kind == ElisionKind::Origin)
        .collect();
    assert_eq!(missing.len(), 1, "{:?}", pack.budget.elided);
    assert_eq!(
        missing[0].selector.as_deref(),
        Some("native-session:pi:golden-never-ingested")
    );

    // An unresolved *primary* is visible: segments[0] is then not the
    // requested primary, and the elision names it.
    let mut spec = golden_spec();
    spec.native_sessions.rotate_right(1);
    let pack = v.build_context_pack(&spec).unwrap();
    assert_eq!(pack.origin.segments[0].harness, "codex");
    assert!(pack
        .budget
        .elided
        .iter()
        .any(|e| e.kind == ElisionKind::Origin
            && e.selector.as_deref() == Some("native-session:pi:golden-never-ingested")));

    // A logical id that matches nothing is recorded too.
    let pack = v
        .build_context_pack(&ContextPackSpec {
            logical_session_id: Some("ls_nobody".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(pack.origin.segments.is_empty());
    assert!(pack
        .budget
        .elided
        .iter()
        .any(|e| e.kind == ElisionKind::Origin
            && e.selector.as_deref() == Some("logical-session:ls_nobody")));
}

#[test]
fn budget_keeps_the_primary_origin_before_older_siblings() {
    let (_dir, v) = golden_vault();
    // Everything fits: siblings first, the primary last, each oldest first.
    let full = v
        .build_context_pack(&ContextPackSpec {
            budget_tokens: 1_000_000,
            ..golden_spec()
        })
        .unwrap();
    let owners: Vec<String> = full
        .turns
        .iter()
        .map(|t| turn_session(&v, t.source_event_id.as_deref().unwrap()))
        .collect();
    let first_primary = owners.iter().position(|s| s == "golden-codex-1").unwrap();
    assert!(owners[..first_primary]
        .iter()
        .all(|s| s == "golden-claude-1"));
    assert!(owners[first_primary..]
        .iter()
        .all(|s| s == "golden-codex-1"));

    // Tight budgets drop sibling turns before any primary turn.
    let primary_turns = owners.len() - first_primary;
    for budget in [1usize, 50, 200, 400, 700, 1_000] {
        let pack = v
            .build_context_pack(&ContextPackSpec {
                budget_tokens: budget,
                ..golden_spec()
            })
            .unwrap();
        let kept: Vec<String> = pack
            .turns
            .iter()
            .map(|t| turn_session(&v, t.source_event_id.as_deref().unwrap()))
            .collect();
        let kept_primary = kept.iter().filter(|s| *s == "golden-codex-1").count();
        if kept.iter().any(|s| s == "golden-claude-1") {
            assert_eq!(
                kept_primary, primary_turns,
                "budget {budget}: a sibling turn was kept while a primary turn was dropped"
            );
        }
        assert!(
            kept_primary >= 1,
            "budget {budget}: primary's newest turn dropped"
        );
        assert_eq!(kept.last().map(String::as_str), Some("golden-codex-1"));
    }
}

#[test]
fn working_state_can_be_excluded_and_its_bytes_go_to_turns() {
    let (_dir, v) = golden_vault();
    let with = v.build_context_pack(&golden_spec()).unwrap();
    assert!(with.working_state.is_some(), "golden sessions have tools");
    let without = v
        .build_context_pack(&ContextPackSpec {
            include_file_effects: false,
            ..golden_spec()
        })
        .unwrap();
    assert!(without.working_state.is_none());
    assert!(without
        .budget
        .elided
        .iter()
        .any(|e| e.kind == ElisionKind::WorkingState
            && e.reason.contains("include_file_effects=false")));
    assert!(
        without.turns.len() >= with.turns.len(),
        "excluding working_state must not cost turns"
    );
    assert_contract(&without, "no working state");
}

#[test]
fn hard_cap_keeps_the_most_turns_that_fit() {
    let (_dir, v) = golden_vault();
    let full = v
        .build_context_pack(&ContextPackSpec {
            budget_tokens: 1_000_000,
            include_file_effects: false,
            ..golden_spec()
        })
        .unwrap();
    let n = full.turns.len();
    let full_len = serde_json::to_vec(&full).unwrap().len();
    let mut prev_kept = 0;
    // Sweep caps from the floor to everything: the pack always fits (or
    // holds nothing optional), and a larger cap never keeps fewer turns.
    for cap in (400..=full_len + 50).step_by(37) {
        let pack = v
            .build_context_pack(&ContextPackSpec {
                budget_tokens: 1_000_000,
                max_pack_bytes: cap,
                include_file_effects: false,
                ..golden_spec()
            })
            .unwrap();
        let len = serde_json::to_vec(&pack).unwrap().len();
        assert!(
            len <= cap || pack.turns.is_empty(),
            "cap {cap}: {len} bytes"
        );
        assert!(pack.turns.len() >= prev_kept, "cap {cap}: kept fewer turns");
        prev_kept = pack.turns.len();
        // Tight: the cap that exactly fits this pack keeps the same turns.
        let again = v
            .build_context_pack(&ContextPackSpec {
                budget_tokens: 1_000_000,
                max_pack_bytes: len,
                include_file_effects: false,
                ..golden_spec()
            })
            .unwrap();
        assert_eq!(again.turns.len(), pack.turns.len(), "cap {cap}");
        if pack.turns.len() < n {
            let elision = pack
                .budget
                .elided
                .iter()
                .find(|e| e.reason.starts_with("hard max_pack_bytes"))
                .expect("hard trim recorded");
            assert_eq!(elision.dropped, Some(n - pack.turns.len()));
        }
    }
    assert_eq!(prev_kept, n);
}
