//! The reference docs list exactly the CLI surface the binary has.
//!
//! `docs/reference/cli.md` has one `` ### `command` `` section per
//! subcommand. Every long flag and positional of that subcommand must appear in
//! its section, and every flag a section's option table names must exist. The
//! global flags live under `## Global options`. Exit codes and `TRACE_VAULT_*`
//! variables are checked against their own pages.

use super::{exit, Cli};
use clap::CommandFactory;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn doc(rel: &str) -> String {
    let path = repo().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// Body of each `### `name`` section, plus `## Global options`.
fn sections(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let heading = line
            .strip_prefix("### `")
            .and_then(|rest| rest.strip_suffix('`'))
            .map(str::to_string)
            .or_else(|| (line == "## Global options").then(|| "(global)".to_string()));
        if let Some(name) = heading {
            current = Some(name.clone());
            out.insert(name, String::new());
        } else if line.starts_with("## ") {
            current = None;
        } else if let Some(name) = &current {
            let body = out.get_mut(name).unwrap();
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// Long flags named in the first cell of an option table row.
fn table_flags(body: &str) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    for line in body.lines() {
        let Some(cell) = line.strip_prefix("| ").and_then(|l| l.split(" |").next()) else {
            continue;
        };
        let mut rest = cell;
        while let Some(at) = rest.find("`--") {
            let tail = &rest[at + 3..];
            let end = tail
                .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                .unwrap_or(tail.len());
            flags.insert(tail[..end].to_string());
            rest = &tail[end..];
        }
    }
    flags
}

#[test]
fn every_command_and_flag_is_in_the_cli_reference() {
    let reference = doc("docs/reference/cli.md");
    let sections = sections(&reference);
    let mut cmd = Cli::command();
    cmd.build();

    let mut global = BTreeSet::new();
    let globals = sections.get("(global)").expect("## Global options section");
    for arg in cmd.get_arguments() {
        let Some(long) = arg.get_long() else { continue };
        global.insert(long.to_string());
        assert!(
            globals.contains(&format!("`--{long}")),
            "global flag --{long} is not under ## Global options in docs/reference/cli.md"
        );
    }

    let mut documented = BTreeSet::new();
    for sub in cmd.get_subcommands() {
        let name = sub.get_name();
        if name == "help" {
            continue;
        }
        documented.insert(name.to_string());
        let body = sections
            .get(name)
            .unwrap_or_else(|| panic!("no ### `{name}` section in docs/reference/cli.md"));
        let mut own = BTreeSet::new();
        for arg in sub.get_arguments() {
            if arg.is_global_set() || matches!(arg.get_id().as_str(), "help" | "version") {
                continue;
            }
            if let Some(long) = arg.get_long() {
                own.insert(long.to_string());
                assert!(
                    body.contains(&format!("`--{long}")),
                    "`{name} --{long}` is not documented in its docs/reference/cli.md section"
                );
            } else if arg.is_positional() {
                let value = arg
                    .get_value_names()
                    .and_then(|names| names.first())
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| arg.get_id().as_str().to_uppercase());
                assert!(
                    body.contains(&format!("<{value}>")),
                    "`{name} <{value}>` is not documented in its docs/reference/cli.md section"
                );
            }
        }
        for flag in table_flags(body) {
            assert!(
                own.contains(&flag) || global.contains(&flag),
                "docs/reference/cli.md documents `{name} --{flag}`, which the binary does not have"
            );
        }
    }

    let stale: Vec<_> = sections
        .keys()
        .filter(|name| *name != "(global)" && !documented.contains(*name))
        .collect();
    assert!(
        stale.is_empty(),
        "docs/reference/cli.md documents commands the binary does not have: {stale:?}"
    );
}

#[test]
fn every_exit_code_is_in_the_exit_code_reference() {
    let reference = doc("docs/reference/exit-codes.md");
    for code in [
        exit::OK,
        exit::ERROR,
        exit::PARTIAL,
        exit::INTEGRITY,
        exit::CONFORMANCE,
        exit::NOT_FOUND,
        exit::USAGE,
        exit::BUSY,
    ] {
        assert!(
            reference.contains(&format!("\n| {code} |")),
            "exit code {code} has no row in docs/reference/exit-codes.md"
        );
    }
}

/// Every test the claim matrix cites still exists, so a claim cannot outlive
/// its evidence.
#[test]
fn every_test_the_claim_matrix_cites_exists() {
    let matrix = doc("docs/concepts/claim-matrix.md");
    let mut cited = BTreeSet::new();
    for line in matrix.lines().filter(|line| line.starts_with("| ")) {
        let Some(tests) = line.split(" | ").nth(1) else {
            continue;
        };
        // Odd pieces are code spans. One followed by `:` is a module or file
        // naming where the tests after it live.
        let pieces: Vec<&str> = tests.split('`').collect();
        for (i, token) in pieces.iter().enumerate() {
            let location = pieces.get(i + 1).is_some_and(|next| next.starts_with(':'));
            let snake = token.contains('_')
                && token.starts_with(|c: char| c.is_ascii_lowercase())
                && token
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if i % 2 == 1 && snake && !location {
                cited.insert(token.to_string());
            }
        }
    }
    assert!(cited.len() > 50, "too few tests cited: {cited:?}");
    let mut tests = BTreeSet::new();
    for entry in std::fs::read_dir(repo().join("crates")).unwrap() {
        let krate = entry.unwrap().path();
        collect_test_names(&krate.join("src"), &mut tests);
        collect_test_names(&krate.join("tests"), &mut tests);
    }
    let missing: Vec<_> = cited.difference(&tests).collect();
    assert!(
        missing.is_empty(),
        "docs/concepts/claim-matrix.md cites tests that do not exist: {missing:?}"
    );
}

/// Names of `#[test]` functions under `dir`.
fn collect_test_names(dir: &Path, names: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_test_names(&path, names);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            for (at, line) in lines.iter().enumerate() {
                let Some(rest) = line.strip_prefix("fn ") else {
                    continue;
                };
                let is_test = lines[at.saturating_sub(3)..at].contains(&"#[test]");
                if let (true, Some(name)) = (is_test, rest.split('(').next()) {
                    names.insert(name.to_string());
                }
            }
        }
    }
}

/// Every `TRACE_VAULT_*` name in production code is documented, so no env var
/// is hidden (AGENTS.md).
#[test]
fn every_trace_vault_env_var_is_documented() {
    let reference = doc("docs/reference/environment.md");
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(repo().join("crates")).unwrap() {
        collect_env_names(&entry.unwrap().path().join("src"), &mut names);
    }
    assert!(names.contains("TRACE_VAULT_DIR"), "{names:?}");
    let missing: Vec<_> = names
        .iter()
        .filter(|name| !reference.contains(*name))
        .collect();
    assert!(missing.is_empty(), "undocumented env vars: {missing:?}");
}

fn collect_env_names(dir: &Path, names: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_env_names(&path, names);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            let mut rest = text.as_str();
            while let Some(at) = rest.find("TRACE_VAULT_") {
                let tail = &rest[at..];
                let end = tail
                    .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                    .unwrap_or(tail.len());
                // The bare prefix is this scanner's own needle, not a variable.
                if end > "TRACE_VAULT_".len() {
                    names.insert(tail[..end].to_string());
                }
                rest = &tail[end..];
            }
        }
    }
}
