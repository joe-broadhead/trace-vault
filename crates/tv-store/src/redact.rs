//! Secret redaction for text that leaves the canonical layer: search
//! documents, Context Packs, audit details, exports and support bundles.
//!
//! [`redact`] runs three passes:
//! 1. **JSON.** When the whole input parses as JSON, a value under a
//!    secret-looking key ([`is_secret_key`]) is replaced whole. Every other
//!    string leaf still goes through passes 2 and 3, so wrapping a credential
//!    in JSON does not hide it.
//! 2. **Embedded JSON.** `"key": value` fragments inside text that is not
//!    JSON as a whole, including the backslash-escaped form.
//! 3. **Free text.** [`RULES`] in order. Specific rules (private keys,
//!    credentialed URLs, `Authorization`, `Bearer`, vendor token formats) run
//!    before the generic `key=value` rule, so a credential is consumed whole
//!    before the generic rule can stop at its first word.
//!
//! [`RedactionLevel::Strict`] adds a fourth pass that masks high-entropy
//! tokens. If any pattern fails to compile, every call returns
//! [`REDACTION_UNAVAILABLE`] instead of its input: redaction fails closed.

use regex::{Captures, Regex, RegexSet};
use serde_json::Value;
use std::sync::OnceLock;

/// Mask for a value under a secret-looking key.
pub const MASK: &str = "[REDACTED]";

/// Returned for every input when the ruleset cannot be compiled.
pub const REDACTION_UNAVAILABLE: &str = "[REDACTED: redaction rules unavailable]";

/// Byte cap on an indexed search document (see [`redact_for_index`]).
pub const INDEX_MAX_BYTES: usize = 8000;

/// How aggressively [`redact`] masks text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedactionLevel {
    /// Known credential formats, secret-looking keys, and `key=value` forms.
    Default,
    /// `Default`, plus any token of 24 or more characters that mixes upper
    /// case, lower case and digits with more than 4 bits of entropy per
    /// character. Hex digests and UUIDs stay readable; random API secrets
    /// without a known prefix are masked. Expect some false positives.
    Strict,
}

/// One free-text rule. `replacement` uses `${n}` group syntax.
pub struct Rule {
    pub name: &'static str,
    pattern: &'static str,
    replacement: &'static str,
}

/// Free-text rules, most specific first. Order matters: see the module docs.
pub const RULES: &[Rule] = &[
    Rule {
        name: "private_key",
        // A whole PEM block, with real or JSON-escaped newlines. A block with
        // no END line (cut by a truncation) is masked to the end of the text.
        pattern: r"(?s)-----BEGIN[A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END[A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|\z)",
        replacement: "[REDACTED_PRIVATE_KEY]",
    },
    Rule {
        name: "url_credentials",
        pattern: r#"(?i)([a-z][a-z0-9+.\-]*://)[^\s/?#@:"'`<>]*:[^\s/?#@"'`<>]+@"#,
        replacement: "${1}[REDACTED]@",
    },
    // No leading `\b` on the header and token rules: JSON-escaped text puts
    // a letter (`\nBearer`, `\nAuthorization`) right before them.
    Rule {
        name: "authorization_header",
        pattern: r#"(?i)((?:proxy-)?authorization)\s*[:=]\s*(?:(?:bearer|basic|digest|token|negotiate|apikey)\s+)?[^\s"'`,;]+"#,
        replacement: "${1}: [REDACTED]",
    },
    Rule {
        name: "bearer",
        pattern: r"(?i)(bearer)\s+[A-Za-z0-9\-._~+/]{8,}=*",
        replacement: "${1} [REDACTED]",
    },
    Rule {
        name: "cookie_header",
        pattern: r#"(?i)((?:set-)?cookie)\s*:\s*[^\r\n"]+"#,
        replacement: "${1}: [REDACTED]",
    },
    Rule {
        name: "anthropic",
        pattern: r"sk-ant-[A-Za-z0-9_\-]{20,}",
        replacement: "[REDACTED_ANTHROPIC]",
    },
    Rule {
        name: "openai_scoped",
        pattern: r"sk-(?:proj|svcacct|admin)-[A-Za-z0-9_\-]{20,}",
        replacement: "[REDACTED_OPENAI]",
    },
    Rule {
        name: "openrouter",
        pattern: r"sk-or-v1-[A-Za-z0-9]{20,}",
        replacement: "[REDACTED_OPENROUTER]",
    },
    Rule {
        name: "openai_legacy",
        // Alphanumeric body only, so kebab-case words (`task-management-…`)
        // are not keys.
        pattern: r"sk-[A-Za-z0-9]{20,}",
        replacement: "[REDACTED_KEY]",
    },
    Rule {
        name: "github_fine_grained",
        pattern: r"github_pat_[A-Za-z0-9_]{22,}",
        replacement: "[REDACTED_GITHUB]",
    },
    Rule {
        name: "github",
        pattern: r"gh[pousr]_[A-Za-z0-9]{20,}",
        replacement: "[REDACTED_GITHUB]",
    },
    Rule {
        name: "gitlab",
        pattern: r"gl(?:pat|dt|rt|ptt|cbt|oas)-[A-Za-z0-9_\-]{20,}",
        replacement: "[REDACTED_GITLAB]",
    },
    Rule {
        name: "aws_access_key_id",
        pattern: r"(?:AKIA|ASIA|ABIA|ACCA|AGPA|AIDA|AIPA|ANPA|ANVA|AROA|APKA|ASCA)[A-Z0-9]{16}",
        replacement: "[REDACTED_AWS]",
    },
    Rule {
        name: "google_api_key",
        pattern: r"AIza[0-9A-Za-z_\-]{35}",
        replacement: "[REDACTED_GOOGLE]",
    },
    Rule {
        name: "xai",
        pattern: r"xai-[A-Za-z0-9]{20,}",
        replacement: "[REDACTED_XAI]",
    },
    Rule {
        name: "huggingface",
        pattern: r"hf_[A-Za-z0-9]{30,}",
        replacement: "[REDACTED_HF]",
    },
    Rule {
        name: "stripe",
        pattern: r"(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}",
        replacement: "[REDACTED_STRIPE]",
    },
    Rule {
        name: "slack",
        pattern: r"xox[abposr]-[A-Za-z0-9\-]{10,}",
        replacement: "[REDACTED_SLACK]",
    },
    Rule {
        name: "npm",
        pattern: r"npm_[A-Za-z0-9]{36,}",
        replacement: "[REDACTED_NPM]",
    },
    Rule {
        name: "pypi",
        pattern: r"pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_\-]{40,}",
        replacement: "[REDACTED_PYPI]",
    },
    Rule {
        name: "telegram_bot",
        pattern: r"[0-9]{5,16}:A[A-Za-z0-9_\-]{34}",
        replacement: "[REDACTED_TELEGRAM]",
    },
    Rule {
        name: "jwt",
        pattern: r"eyJ[A-Za-z0-9_\-]{5,}\.[A-Za-z0-9_\-]{5,}\.[A-Za-z0-9_\-]*",
        replacement: "[REDACTED_JWT]",
    },
    Rule {
        name: "cli_flag",
        pattern: r#"(?i)(--?(?:[a-z0-9]+-)*(?:password|passwd|passphrase|token|secret|api-?key|access-?key|client-?secret))(\s+|=)[^\s\[\-"'][^\s"']*"#,
        replacement: "${1}${2}[REDACTED]",
    },
    Rule {
        name: "key_value",
        // A secret-looking name, `:` or `=`, then a value. The name may carry
        // a prefix (`GITHUB_TOKEN`, `apiToken`, `x-api-key`) but must end at
        // a word boundary, so `max_tokens` and `token_count` are left alone.
        // A value that starts with `[` is already a redaction marker.
        pattern: r#"(?i)\b((?:[a-z0-9]+[_.\-]?)*?(?:api[_\-]?key|access[_\-]?key|secret[_\-]?key|private[_\-]?key|signing[_\-]?key|client[_\-]?secret|secret|password|passwd|passphrase|token|credentials?))\b(\s*[:=]\s*)(?:(?:bearer|basic|token)\s+)?(?:"[^"\n]*"|'[^'\n]*'|[^\s"'`,;&\[\]{}()<>][^\s"'`,;&\]{}()<>]*)"#,
        replacement: "${1}${2}[REDACTED]",
    },
];

/// `"key": value` inside text that is not JSON as a whole. The key is checked
/// with [`is_secret_key`] in the replacement closure.
const EMBEDDED_JSON: &str =
    r#""([A-Za-z0-9_.\- ]{1,64})"(\s*:\s*)("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\s,}\]]+)"#;

/// The same, with backslash-escaped quotes (`{\"token\":\"…\"}`).
const EMBEDDED_JSON_ESCAPED: &str =
    r#"\\"([A-Za-z0-9_.\- ]{1,64})\\"(\s*:\s*)(\\"(?:[^"\\]|\\[^"])*\\"|[^\s,}\]\\]+)"#;

/// Candidate tokens for the Strict entropy pass.
const ENTROPY_TOKEN: &str = r"[A-Za-z0-9+/_\-]{24,}={0,2}";

struct Compiled {
    prefilter: RegexSet,
    rules: Vec<(Regex, &'static str)>,
    embedded: Regex,
    embedded_escaped: Regex,
    entropy_token: Regex,
}

fn compile() -> Result<Compiled, String> {
    let rules = RULES
        .iter()
        .map(|r| {
            Regex::new(r.pattern)
                .map(|re| (re, r.replacement))
                .map_err(|e| format!("redaction rule {}: {e}", r.name))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let prefilter = RegexSet::new(RULES.iter().map(|r| r.pattern))
        .map_err(|e| format!("redaction prefilter: {e}"))?;
    let re = |name: &str, p: &str| Regex::new(p).map_err(|e| format!("redaction {name}: {e}"));
    Ok(Compiled {
        prefilter,
        rules,
        embedded: re("embedded json", EMBEDDED_JSON)?,
        embedded_escaped: re("escaped embedded json", EMBEDDED_JSON_ESCAPED)?,
        entropy_token: re("entropy token", ENTROPY_TOKEN)?,
    })
}

fn compiled() -> Result<&'static Compiled, &'static str> {
    static C: OnceLock<Result<Compiled, String>> = OnceLock::new();
    C.get_or_init(compile).as_ref().map_err(String::as_str)
}

/// Compile the ruleset and return how many free-text rules are active.
///
/// An error names the pattern that failed. Every [`redact`] call returns
/// [`REDACTION_UNAVAILABLE`] in that state.
pub fn self_check() -> Result<usize, String> {
    compiled().map(|c| c.rules.len()).map_err(str::to_string)
}

/// Redact `input` at `level`. Never truncates.
pub fn redact(input: &str, level: RedactionLevel) -> String {
    let Ok(c) = compiled() else {
        return REDACTION_UNAVAILABLE.to_string();
    };
    let trimmed = input.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(mut v) = serde_json::from_str::<Value>(input) {
            redact_json_value(c, &mut v, level);
            return v.to_string();
        }
    }
    redact_free_text(c, input, level)
}

/// The redacted projection stored in `search_docs` and FTS: [`redact`] at
/// the default level, cut to [`INDEX_MAX_BYTES`] on a char boundary with a
/// trailing `…`. `verify` recomputes it, so it must stay deterministic.
pub fn redact_for_index(input: &str) -> String {
    let mut out = redact(input, RedactionLevel::Default);
    if out.len() > INDEX_MAX_BYTES {
        let mut end = INDEX_MAX_BYTES;
        while end > 0 && !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    out
}

/// Whether a JSON object key names a secret. Matching is on the normalised
/// key (lower case, `_` `-` `.` and spaces removed), so `accessToken`,
/// `access_token` and `access-token` are the same key.
pub fn is_secret_key(key: &str) -> bool {
    let k: String = key
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | '.' | ' '))
        .flat_map(char::to_lowercase)
        .collect();
    const EXACT: &[&str] = &[
        "auth",
        "authorization",
        "proxyauthorization",
        "bearer",
        "cookie",
        "setcookie",
        "credential",
        "credentials",
        "secret",
        "token",
        "passwd",
        "passphrase",
        "privatekey",
        "connectionstring",
    ];
    const SUFFIX: &[&str] = &[
        "token",
        "secret",
        "apikey",
        "accesskey",
        "secretkey",
        "privatekey",
        "signingkey",
        "encryptionkey",
        "masterkey",
        "credentials",
        "credential",
        "cookie",
        "passphrase",
        "passwd",
    ];
    EXACT.contains(&k.as_str()) || k.contains("password") || SUFFIX.iter().any(|s| k.ends_with(s))
}

fn redact_json_value(c: &Compiled, v: &mut Value, level: RedactionLevel) {
    match v {
        Value::Object(map) => {
            for (k, child) in map.iter_mut() {
                if is_secret_key(k) {
                    // `null` and booleans carry no secret; keep their shape.
                    if !matches!(child, Value::Null | Value::Bool(_)) {
                        *child = Value::String(MASK.to_string());
                    }
                } else {
                    redact_json_value(c, child, level);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_json_value(c, item, level);
            }
        }
        Value::String(s) => {
            let out = redact_free_text(c, s, level);
            if out != *s {
                *s = out;
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn redact_free_text(c: &Compiled, input: &str, level: RedactionLevel) -> String {
    let mut out = if input.contains('"') {
        mask_embedded(&c.embedded, input)
    } else {
        input.to_string()
    };
    if out.contains("\\\"") {
        out = mask_embedded(&c.embedded_escaped, &out);
    }
    // One pass finds the rules that can match. Replacement markers never
    // match a later rule, so skipping the rest is exact.
    let hits = c.prefilter.matches(&out);
    if hits.matched_any() {
        for idx in hits.iter() {
            let (re, rep) = &c.rules[idx];
            if let std::borrow::Cow::Owned(s) = re.replace_all(&out, *rep) {
                out = s;
            }
        }
    }
    if level == RedactionLevel::Strict {
        out = mask_high_entropy(&c.entropy_token, &out);
    }
    out
}

fn mask_embedded(re: &Regex, input: &str) -> String {
    re.replace_all(input, |caps: &Captures<'_>| {
        let key = &caps[1];
        let value = &caps[3];
        let carries_secret = !matches!(value, "null" | "true" | "false");
        if is_secret_key(key) && carries_secret {
            let quote = if value.starts_with("\\\"") {
                "\\\""
            } else {
                "\""
            };
            let lead = &caps[0][..caps[0].len() - caps[2].len() - value.len()];
            format!("{lead}{}{quote}{MASK}{quote}", &caps[2])
        } else {
            caps[0].to_string()
        }
    })
    .into_owned()
}

fn mask_high_entropy(re: &Regex, input: &str) -> String {
    re.replace_all(input, |caps: &Captures<'_>| {
        let tok = &caps[0];
        if looks_random(tok) {
            "[REDACTED_HIGH_ENTROPY]".to_string()
        } else {
            tok.to_string()
        }
    })
    .into_owned()
}

/// Mixed case plus digits and more than 4 bits of Shannon entropy per byte.
/// Hex can never exceed 4 bits, so digests and UUIDs are never masked.
fn looks_random(tok: &str) -> bool {
    let b = tok.as_bytes();
    if !(b.iter().any(u8::is_ascii_uppercase)
        && b.iter().any(u8::is_ascii_lowercase)
        && b.iter().any(u8::is_ascii_digit))
    {
        return false;
    }
    let mut counts = [0usize; 256];
    for &x in b {
        counts[x as usize] += 1;
    }
    let n = b.len() as f64;
    let entropy: f64 = counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum();
    entropy > 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_compiles() {
        assert_eq!(self_check(), Ok(RULES.len()));
    }

    #[test]
    fn rule_names_are_unique() {
        let mut names: Vec<&str> = RULES.iter().map(|r| r.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len(), "duplicate rule name");
    }

    #[test]
    fn secret_keys_match_in_every_case_style() {
        for k in [
            "accessToken",
            "access_token",
            "access-token",
            "apiToken",
            "secretAccessKey",
            "AWS_SECRET_ACCESS_KEY",
            "x-api-key",
            "X-Api-Key",
            "cookie",
            "Set-Cookie",
            "credentials",
            "client_secret",
            "password_hash",
            "Authorization",
            "refreshToken",
        ] {
            assert!(is_secret_key(k), "{k}");
        }
        for k in [
            "tokens",
            "input_tokens",
            "maxTokens",
            "token_count",
            "tokenizer",
            "author",
            "path",
            "key",
            "role",
            // Agent session ids identify a transcript; they are not secrets.
            "sessionId",
            "session_id",
        ] {
            assert!(!is_secret_key(k), "{k}");
        }
    }

    #[test]
    fn strict_masks_high_entropy_tokens_that_default_keeps() {
        let secret = ["wJalrXUtnFEMI", "K7MDENGbPxRfiCY", "EXAMPLEKEY29"].concat();
        let text = format!("aws secret {secret} here");
        assert!(redact(&text, RedactionLevel::Default).contains(&secret));
        let strict = redact(&text, RedactionLevel::Strict);
        assert!(!strict.contains(&secret), "{strict}");
        assert!(strict.contains("[REDACTED_HIGH_ENTROPY]"), "{strict}");
    }

    #[test]
    fn strict_keeps_digests_ids_and_paths() {
        for text in [
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "123e4567-e89b-12d3-a456-426614174000",
            "sess_0123456789abcdef0123456789abcdef",
            "src/components/MyComponent.tsx",
            "handleUserAuthentication2",
            "a perfectly ordinary sentence about deploys",
        ] {
            assert_eq!(redact(text, RedactionLevel::Strict), text);
        }
    }

    #[test]
    fn a_secret_past_the_index_cap_never_reaches_the_index() {
        // The whole value is redacted before the cut, so a JSON object the
        // cut would break still has its secret masked.
        let pad = "x".repeat(INDEX_MAX_BYTES + 1000);
        let raw = format!(r#"{{"pad":"{pad}","secret_key":"supersecret"}}"#);
        let s = redact_for_index(&raw);
        assert!(!s.contains("supersecret"), "{s}");
        assert!(s.chars().count() <= INDEX_MAX_BYTES + 1);
    }

    #[test]
    fn index_projection_is_capped() {
        let long = "x".repeat(INDEX_MAX_BYTES + 100);
        let out = redact_for_index(&long);
        assert!(out.len() <= INDEX_MAX_BYTES + '…'.len_utf8());
        assert!(out.ends_with('…'));
        assert_eq!(redact(&long, RedactionLevel::Default), long);
    }
}
