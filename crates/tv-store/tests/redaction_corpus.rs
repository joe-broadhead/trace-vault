//! Redaction corpus: one positive and one negative case per rule, plus a
//! seeded property test that a secret survives no prefix, suffix, or JSON
//! wrapping.
//!
//! Every secret is assembled at runtime from a prefix and a body, so no
//! complete credential-shaped literal sits in the source for a scanner to flag.
//! The assertions check the *body*: the part that makes the credential usable.

use tv_store::derive::redact_text;
use tv_store::redact::{redact, RedactionLevel, RULES};

/// Join the parts of a synthetic credential.
fn cat(parts: &[&str]) -> String {
    parts.concat()
}

/// A deterministic alphanumeric body of `len` bytes, distinct per `seed`.
fn body(seed: u64, len: usize) -> String {
    const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = SplitMix(seed);
    (0..len)
        .map(|_| ALPHA[(rng.next() % ALPHA.len() as u64) as usize] as char)
        .collect()
}

/// SplitMix64: tiny, seeded, dependency-free.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// `(rule, input, secret that must not survive)`.
fn positives() -> Vec<(&'static str, String, String)> {
    let b20 = body(1, 20);
    let b32 = body(2, 32);
    let b36 = body(3, 36);
    let b40 = body(4, 40);
    let b48 = body(5, 48);
    let up16: String = body(6, 64)
        .chars()
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .take(16)
        .collect();
    let aiza = cat(&["AIza", "Sy", &body(7, 33)]);
    let tg = cat(&["123456789", ":", "AA", &body(8, 33)]);
    let jwt = cat(&[
        "eyJ",
        "hbGciOiJIUzI1NiJ9",
        ".",
        "eyJ",
        "zdWIiOiIxMjM0NTY3ODkwIn0",
        ".",
        &body(9, 43),
    ]);
    let pem_body = cat(&["MIIEow", "IBAAKCAQEA", &body(10, 60)]);
    let pem = cat(&[
        "-----BEGIN RSA ",
        "PRIVATE KEY-----\n",
        &pem_body,
        "\n-----END RSA ",
        "PRIVATE KEY-----",
    ]);
    let pem_escaped = cat(&[
        "-----BEGIN OPENSSH ",
        "PRIVATE KEY-----\\n",
        &pem_body,
        "\\n-----END OPENSSH ",
        "PRIVATE KEY-----",
    ]);
    let pem_truncated = cat(&["-----BEGIN ", "PRIVATE KEY-----\n", &pem_body]);

    vec![
        // The confirmed leak: the generic `key: value` rule ate `Bearer`.
        (
            "authorization_header",
            cat(&["Authorization: Bearer ", "abc123def456ghi"]),
            "abc123def456ghi".into(),
        ),
        (
            "authorization_header",
            cat(&[
                "curl -H \"Authorization: Bearer ",
                "eyJhbGciOi.payload.sig",
                "\" https://api.example.com",
            ]),
            "payload.sig".into(),
        ),
        (
            "authorization_header",
            cat(&["authorization: basic ", "dXNlcjpwYXNzd29yZA=="]),
            "dXNlcjpwYXNzd29yZA".into(),
        ),
        (
            "authorization_header",
            cat(&["Proxy-Authorization: Bearer ", &b20]),
            b20.clone(),
        ),
        (
            "bearer",
            cat(&["token is Bearer ", "abc123def456ghi", " ok"]),
            "abc123def456ghi".into(),
        ),
        (
            "anthropic",
            cat(&["key ", "sk-ant-", "api03-", &b48]),
            b48.clone(),
        ),
        (
            "openai_scoped",
            cat(&["OPENAI ", "sk-proj-", &b48]),
            b48.clone(),
        ),
        (
            "openai_scoped",
            cat(&["svc ", "sk-svcacct-", &b40]),
            b40.clone(),
        ),
        (
            "openrouter",
            cat(&["router ", "sk-or-v1-", &b48]),
            b48.clone(),
        ),
        ("openai_legacy", cat(&["old ", "sk-", &b32]), b32.clone()),
        (
            "github_fine_grained",
            cat(&["github_pat_", "11ABCDEFG0", "_", &b48]),
            b48.clone(),
        ),
        ("github", cat(&["ghp_", &b36]), b36.clone()),
        ("github", cat(&["gho_", &b36]), b36.clone()),
        ("github", cat(&["ghu_", &b36]), b36.clone()),
        ("github", cat(&["ghs_", &b36]), b36.clone()),
        ("github", cat(&["ghr_", &b36]), b36.clone()),
        ("gitlab", cat(&["glpat-", &b20]), b20.clone()),
        (
            "aws_access_key_id",
            cat(&["id=", "AKIA", &up16]),
            up16.clone(),
        ),
        ("aws_access_key_id", cat(&["ASIA", &up16]), up16.clone()),
        (
            "google_api_key",
            cat(&["key=", &aiza]),
            aiza[4..].to_string(),
        ),
        ("xai", cat(&["xai-", &b48]), b48.clone()),
        ("huggingface", cat(&["hf_", &b36]), b36.clone()),
        ("stripe", cat(&["sk_live_", &b32]), b32.clone()),
        ("stripe", cat(&["rk_live_", &b32]), b32.clone()),
        ("stripe", cat(&["sk_test_", &b32]), b32.clone()),
        (
            "slack",
            cat(&["xoxb-", "1234567890", "-", &b20]),
            b20.clone(),
        ),
        (
            "slack",
            cat(&["xoxp-", "1234567890", "-", &b20]),
            b20.clone(),
        ),
        ("slack", cat(&["xoxa-", "2-", &b20]), b20.clone()),
        ("slack", cat(&["xoxr-", &b20]), b20.clone()),
        ("npm", cat(&["npm_", &b36]), b36.clone()),
        (
            "pypi",
            cat(&["pypi-", "AgEIcHlwaS5vcmc", &b48]),
            b48.clone(),
        ),
        ("telegram_bot", cat(&["bot ", &tg]), tg[10..].to_string()),
        (
            "jwt",
            cat(&["jwt=", &jwt, " end"]),
            jwt[jwt.len() - 43..].to_string(),
        ),
        ("private_key", pem.clone(), pem_body.clone()),
        ("private_key", pem_escaped.clone(), pem_body.clone()),
        ("private_key", pem_truncated.clone(), pem_body.clone()),
        (
            "url_credentials",
            cat(&[
                "git clone https://alice:",
                "s3cr3tP4ssw0rd",
                "@example.com/r.git",
            ]),
            "s3cr3tP4ssw0rd".into(),
        ),
        (
            "url_credentials",
            cat(&["postgres://app:", "hunter2pw", "@db.internal:5432/app"]),
            "hunter2pw".into(),
        ),
        (
            "url_credentials",
            cat(&["redis://:", "redispass99", "@cache:6379"]),
            "redispass99".into(),
        ),
        (
            "cookie_header",
            cat(&["Cookie: session=", "c00kie5ess10n", "; theme=dark"]),
            "c00kie5ess10n".into(),
        ),
        (
            "cookie_header",
            cat(&["Set-Cookie: sid=", "xyz789sid", "; HttpOnly"]),
            "xyz789sid".into(),
        ),
        (
            "cli_flag",
            cat(&["mytool --password ", "hunter2cli", " --verbose"]),
            "hunter2cli".into(),
        ),
        (
            "cli_flag",
            cat(&["gh --token=", "tok123abcflag"]),
            "tok123abcflag".into(),
        ),
        (
            "key_value",
            cat(&["api_key=", "abc123secretvalue"]),
            "abc123secretvalue".into(),
        ),
        (
            "key_value",
            cat(&["password: ", "hunter2"]),
            "hunter2".into(),
        ),
        (
            "key_value",
            cat(&["PASSWORD=\"", "hunter two", "\""]),
            "hunter two".into(),
        ),
        (
            "key_value",
            cat(&["export GITHUB_TOKEN=", "plainvalue123"]),
            "plainvalue123".into(),
        ),
        (
            "key_value",
            cat(&["AWS_SECRET_ACCESS_KEY=", "wJalrXUtnFEMIK7MDENG"]),
            "wJalrXUtnFEMIK7MDENG".into(),
        ),
        (
            "key_value",
            cat(&["client_secret = '", "cs-abc-123", "'"]),
            "cs-abc-123".into(),
        ),
        (
            "key_value",
            cat(&["x-api-key: ", "k-123-abc"]),
            "k-123-abc".into(),
        ),
        (
            "key_value",
            cat(&["accessToken=", "camel123tok"]),
            "camel123tok".into(),
        ),
        (
            "key_value",
            cat(&["apiToken: ", "camel456tok"]),
            "camel456tok".into(),
        ),
        // JSON: the key walk must not short-circuit the free-text rules.
        (
            "json_leaf",
            format!(
                r#"{{"cmd":"curl -H 'Authorization: Bearer {}' https://x"}}"#,
                "abc123def456ghi"
            ),
            "abc123def456ghi".into(),
        ),
        (
            "json_leaf",
            format!(r#"{{"output":"the key is {}"}}"#, cat(&["sk-ant-", &b48])),
            b48.clone(),
        ),
        (
            "json_leaf",
            format!(r#"{{"items":[1,{{"note":"{}"}}]}}"#, cat(&["ghp_", &b36])),
            b36.clone(),
        ),
        (
            "json_key",
            r#"{"accessToken":"at-123-json"}"#.into(),
            "at-123-json".into(),
        ),
        (
            "json_key",
            r#"{"apiToken":"t1-json-value"}"#.into(),
            "t1-json-value".into(),
        ),
        (
            "json_key",
            r#"{"secretAccessKey":"wJalrXUtnFEMIjson"}"#.into(),
            "wJalrXUtnFEMIjson".into(),
        ),
        (
            "json_key",
            r#"{"x-api-key":"xk1-json-value"}"#.into(),
            "xk1-json-value".into(),
        ),
        (
            "json_key",
            r#"{"cookie":"c=cookie-json-1"}"#.into(),
            "cookie-json-1".into(),
        ),
        (
            "json_key",
            r#"{"credentials":{"user":"u","pass":"credpass-json"}}"#.into(),
            "credpass-json".into(),
        ),
        (
            "json_key",
            r#"{"headers":{"Authorization":"Bearer hdr-json-tok"}}"#.into(),
            "hdr-json-tok".into(),
        ),
        (
            "json_key",
            r#"{"client_secret":918273645}"#.into(),
            "918273645".into(),
        ),
        (
            "json_key",
            r#"{"auth-token":"kebab-json-tok"}"#.into(),
            "kebab-json-tok".into(),
        ),
        (
            "embedded_json",
            r#"log line {"password":"hunter2embedded"} trailing"#.into(),
            "hunter2embedded".into(),
        ),
        (
            "embedded_json",
            r#"log line {"refreshToken": "rt-embedded-1", "x": 1"#.into(),
            "rt-embedded-1".into(),
        ),
        (
            "embedded_json_escaped",
            r#"payload={\"token\":\"esc-secret-1\"}"#.into(),
            "esc-secret-1".into(),
        ),
    ]
}

/// `(rule, text that must come back unchanged)`. `general` cases belong to
/// no single rule.
fn negatives() -> Vec<(&'static str, &'static str)> {
    vec![
        ("private_key", "-----BEGIN CERTIFICATE-----"),
        ("private_key", "-----BEGIN PUBLIC KEY-----"),
        ("url_credentials", "https://example.com/path?x=1"),
        ("url_credentials", "alice@example.com"),
        ("url_credentials", "https://example.com:8080/a@b"),
        ("authorization_header", "authorization is required"),
        ("bearer", "the bearer of bad news"),
        ("cookie_header", "the cookie jar is empty"),
        ("anthropic", "sk-ant-short"),
        ("openai_scoped", "sk-proj-short"),
        ("openrouter", "sk-or-v1-short"),
        ("openai_legacy", "task-management-dashboard-component"),
        ("openai_legacy", "sk-short"),
        ("github_fine_grained", "github_pat_short"),
        ("github", "ghp_short and gh_cli"),
        ("gitlab", "glpat-x"),
        ("aws_access_key_id", "AKIA is a prefix, not a key"),
        ("google_api_key", "AIza short"),
        ("xai", "xai-short; xai is a company"),
        ("huggingface", "hf_model"),
        ("stripe", "sk_live_short"),
        ("slack", "xoxb-short"),
        ("npm", "npm_config"),
        ("pypi", "pypi-upload"),
        ("telegram_bot", "meet at 12:30 PM, ratio 123456:Abc"),
        ("jwt", "eyJ alone, and a.b.c"),
        ("cli_flag", "--token-file path/to/file --max-tokens 5"),
        ("key_value", "max_tokens=4096"),
        ("key_value", "token_count: 5"),
        ("key_value", "passwordless login is enabled"),
        ("general", "hello fixture"),
        ("general", "src/main.rs and foo-bar"),
        (
            "general",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        ("general", "123e4567-e89b-12d3-a456-426614174000"),
        ("general", "Basic understanding of rust"),
        ("general", "cwd=/tmp/demo"),
        ("general", "sess_0123456789abcdef0123456789abcdef"),
    ]
}

#[test]
fn every_rule_has_positive_and_negative_cases() {
    let pos: Vec<&str> = positives().iter().map(|(r, _, _)| *r).collect();
    let neg: Vec<&str> = negatives().iter().map(|(r, _)| *r).collect();
    for rule in RULES {
        assert!(
            pos.contains(&rule.name),
            "no positive case for {}",
            rule.name
        );
        assert!(
            neg.contains(&rule.name),
            "no negative case for {}",
            rule.name
        );
    }
    assert_eq!(
        tv_store::redact::self_check(),
        Ok(RULES.len()),
        "every rule must compile; a failed pattern makes redaction fail closed"
    );
}

#[test]
fn strict_adds_high_entropy_detection() {
    // Random-looking secret with no vendor prefix and no key name.
    let secret = cat(&["Zx9", &body(42, 37)]);
    let text = format!("export blob {secret} done");
    assert!(redact(&text, RedactionLevel::Default).contains(&secret));
    let strict = redact(&text, RedactionLevel::Strict);
    assert!(!strict.contains(&secret), "{strict}");
    // Strict is a superset of the default rules.
    for (rule, input, leaked) in positives() {
        let out = redact(&input, RedactionLevel::Strict);
        assert!(!out.contains(&leaked), "strict {rule}: {out}");
    }
    for (_, input) in negatives() {
        assert_eq!(redact(input, RedactionLevel::Strict), input);
    }
}

#[test]
fn every_rule_redacts_its_positive_cases() {
    let mut leaks = Vec::new();
    for (rule, input, secret) in positives() {
        let out = redact_text(&input);
        if out.contains(&secret) {
            leaks.push(format!("{rule}: {input:?} -> {out:?}"));
        }
        if !out.contains("REDACTED") {
            leaks.push(format!("{rule}: no redaction marker in {out:?}"));
        }
    }
    assert!(leaks.is_empty(), "leaks:\n{}", leaks.join("\n"));
}

#[test]
fn negative_cases_are_left_alone() {
    let mut changed = Vec::new();
    for (_, input) in negatives() {
        let out = redact_text(input);
        if out != input {
            changed.push(format!("{input:?} -> {out:?}"));
        }
    }
    assert!(changed.is_empty(), "over-redacted:\n{}", changed.join("\n"));
}

#[test]
fn non_secret_json_round_trips() {
    for input in [
        r#"{"tokens":{"input":1,"output":2}}"#,
        r#"{"input_tokens":11115,"output_tokens":24,"role":"user"}"#,
        r#"{"isSecret":false,"token":null}"#,
        r#"{"path":"src/main.rs","text":"hello fixture"}"#,
        r#"{"sessionId":"claude-sess-1","session_id":"codex-sess-1"}"#,
    ] {
        let out = redact_text(input);
        let a: serde_json::Value = serde_json::from_str(input).unwrap();
        let b: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(a, b, "{input} -> {out}");
    }
}

/// `(prefix, body alphabet, body length)` for each prefixed credential family.
fn families() -> Vec<(&'static str, &'static [u8], usize)> {
    const AN: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    const AN_DASH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    vec![
        ("sk-ant-api03-", AN_DASH, 60),
        ("sk-proj-", AN_DASH, 48),
        ("sk-svcacct-", AN_DASH, 48),
        ("sk-or-v1-", AN, 64),
        ("sk-", AN, 40),
        ("github_pat_", AN, 60),
        ("ghp_", AN, 36),
        ("ghs_", AN, 36),
        ("glpat-", AN_DASH, 20),
        ("AKIA", UPPER, 16),
        ("ASIA", UPPER, 16),
        ("AIza", AN_DASH, 35),
        ("xai-", AN, 64),
        ("hf_", AN, 34),
        ("sk_live_", AN, 32),
        ("rk_live_", AN, 32),
        ("xoxb-", AN, 40),
        ("xoxp-", AN, 40),
        ("npm_", AN, 36),
        ("Bearer ", AN, 32),
        ("Authorization: Bearer ", AN, 32),
        ("authorization=", AN, 24),
        ("password=", AN, 24),
        ("https://user:", AN, 24),
    ]
}

#[test]
fn property_prefixed_secrets_never_survive() {
    const WORDS: &[&str] = &[
        "deploy", "the", "key", "is", "export", "ENV", "run", "curl", "note", "x", "Q", "9",
    ];
    const SEPS: &[&str] = &[
        " ", "=", ": ", "\"", "'", "(", "\n", "\t", ",", "[", "`", "x", "Q", "9", "",
    ];
    const ENDS: &[&str] = &[" ", "\n", "\"", ",", ")", "'", "`", ";", ""];
    let fams = families();
    let mut rng = SplitMix(0x7472_6163_6576_6175);
    let mut leaks = Vec::new();
    for _ in 0..4000 {
        let (prefix, alpha, len) = fams[rng.below(fams.len())];
        let secret_body: String = (0..len)
            .map(|_| alpha[rng.below(alpha.len())] as char)
            .collect();
        let mut secret = format!("{prefix}{secret_body}");
        if prefix.starts_with("https://") {
            secret.push_str("@example.com/x");
        }
        let mut text = String::new();
        for _ in 0..rng.below(4) {
            text.push_str(WORDS[rng.below(WORDS.len())]);
            text.push(' ');
        }
        text.push_str(SEPS[rng.below(SEPS.len())]);
        text.push_str(&secret);
        text.push_str(ENDS[rng.below(ENDS.len())]);
        for _ in 0..rng.below(3) {
            text.push_str(WORDS[rng.below(WORDS.len())]);
            text.push(' ');
        }
        let input = match rng.below(4) {
            0 => text,
            1 => serde_json::json!({ "note": text }).to_string(),
            2 => serde_json::json!({ "items": [1, { "output": text }] }).to_string(),
            _ => format!("prefix {{\"msg\": {}}} tail", serde_json::json!(text)),
        };
        let out = redact_text(&input);
        if out.contains(&secret_body) {
            leaks.push(format!("{input:?} -> {out:?}"));
        }
    }
    assert!(
        leaks.is_empty(),
        "{} leaks, first: {}",
        leaks.len(),
        leaks.first().map(String::as_str).unwrap_or("")
    );
}
