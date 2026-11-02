# Claim matrix

Each claim trace-vault's documentation makes, the tests that check it, and its
limits. Test names are function names: a unit test sits in the module named
before it, an integration test in `crates/<crate>/tests/<file>.rs`.
`crates/tv-cli/src/docs_drift.rs` fails if a test named in the Tests column no
longer exists. What is **not** claimed is at the end and in
[Limitations](limitations.md).

## Collection

| Claim | Tests | Limits |
|---|---|---|
| Collection is read-only: JSONL is opened read-only, SQLite is copied with the online backup API from a `mode=ro` connection and the copy is read. | tv-domain `encoding`: `sqlite_uri_is_windows_safe`; tv-ingest `sqlite_snap`: `backup_snapshot`, `snapshot_completes_while_a_wal_writer_is_mid_transaction`, `snapshot_under_an_exclusive_writer_times_out_cleanly` | By construction; no test compares a store's bytes before and after an ingest. |
| Zero silent drops: every record read ends stored, quarantined, excluded or failed with a reason, and a failing source does not stop the others. | tv-ingest `pipeline`: `oversized_line_is_quarantined_and_the_source_moves_on`, `unreadable_file_does_not_stop_the_other_sources`, `unopenable_file_is_a_source_error_and_the_run_finishes`, `a_failed_final_cursor_commit_is_reported_and_leaves_the_source_unsettled`, `a_refused_walk_root_is_an_error_not_a_clean_pass`; `discover`: `unrecognized_files_are_counted_and_skipped_unless_opted_in`; `search.rs`: `punctuation_only_query_is_an_explicit_error` | Unrecognised files are counted, not ingested, unless `--include-unrecognized`. |
| Exact provenance: every raw record keeps its bytes, hash and coordinate, and coordinate conflicts are caught. | tv-store `fault_injection.rs`: `sequential_commits_verify_clean_with_exact_counts`; `verify`: `jsonl_detects_gap_and_overlap`, `jsonl_first_span_must_start_at_zero`, `sqlite_hwm_detects_past_evidence`; tv-ingest `jsonl`: `prefix_commitment_changes_when_middle_rewritten` | |
| Idempotent incremental ingest, for JSONL and for SQLite stores updated in place. | tv-store `fault_injection.rs`: `recommitted_batch_is_previously_seen_not_reinserted`; tv-ingest `pipeline`: `unchanged_jsonl_is_settled_and_not_rehashed`, `unchanged_sqlite_skips_snapshot_until_wal_or_unset_tag`; `sqlite_in_place.rs`: `an_updated_opencode_part_is_one_new_observation_of_its_coordinate`, `a_pass_over_a_changed_file_with_unchanged_rows_reads_nothing`, `a_hermes_session_rewritten_in_place_is_one_new_observation`, `a_pi_durable_entry_rewritten_in_place_is_one_new_observation` | A replaced or shrunk SQLite file starts a new generation and is read again. |
| Atomic cursor and data commits: a failed batch never advances its cursor. | tv-ingest `cursor_atomicity.rs`: `failed_batch_does_not_persist_advanced_cursor`, `successful_then_failed_preserves_last_good_cursor`; tv-store `inject_fault.rs`: `inject_commit_fail_leaves_cursor_unmoved`, `inject_fail_after_batch_index` | `scripts/fault-kill-harness.sh` also kills a real ingest with `kill -9`. |
| Cursors resume exactly. | tv-ingest `jsonl`: `resume_from_cursor`, `partial_final_line_does_not_advance`, `complete_final_record_without_newline_is_ingested`; `sqlite_stage_cursor.rs`: `empty_batch_commits_cursor_stage_transition` | |
| Bounded resources: an oversized line is quarantined without buffering, a huge first ingest proceeds in bounded passes, cursors stay small, packs meet their caps. | tv-ingest `jsonl`: `oversized_line_is_hashed_as_a_stub_and_the_reader_moves_on`; `pipeline`: `a_spent_batch_budget_is_progress_and_the_next_pass_continues`; `sqlite_in_place.rs`: `cursor_and_batch_rows_stay_small_as_the_store_grows`; `context_pack.rs`: `hard_cap_meets_the_bound_or_reaches_its_floor` | `scale_budgets.rs`: `ingest_2k_records_within_budget` asserts wall-clock time and is `#[ignore]`d by default. |
| Discovery reads only what it is pointed at: home, its ancestors and mount points are refused; files are classified by their path below the root; refresh walks only the origin providers' stores. | tv-ingest `discover`: `home_its_ancestors_and_mount_points_are_not_walk_roots`, `a_store_under_a_claude_named_directory_keeps_its_provider`, `heavy_non_trace_directories_are_not_walked`; `config`: `refresh_roots_for_pi_does_not_include_claude_home`; tv-cli `context_pack.rs`: `refresh_root_does_not_also_ingest_pi_or_known` | An explicit `--root` is walked as given. |
| Provider adapters match their fixtures and named-version schema checks. | tv-adapters `schema_drift.rs`: `pi_1_3_pairs_nested_message_tool_calls`, `codex_pairs_custom_and_tool_search_calls`, `opencode_v2_parent_id_is_the_session_parent`, `hermes_reads_real_timestamps`; `harness_parity.rs`: `goose_pairs_tool_request_and_response`, `prime_pairs_tool_call_and_result`; and `trace-vault conformance` over `fixtures/providers/` | See [provider classes](../providers/SUPPORT_MATRIX.md#classes). |

## Evidence model

| Claim | Tests | Limits |
|---|---|---|
| Deterministic identities: ids come from canonical encodings, independent of key order and batch size. | tv-domain `encoding`: `key_order_independent`; `ids`: `deterministic`; tv-store `property_differential.rs`: `differential_batch_size_same_final_count` | |
| Derived layers rebuild byte for byte. | tv-ingest `derived_rebuild.rs`: `rebuild_is_byte_stable`; tv-store `property_differential.rs`: `differential_rebuild_idempotent` | |
| Lineage: native parents, subagents and branches are kept as session and event parents. | tv-ingest `claude_sidechains.rs`: `subagent_turns_are_child_sessions_of_the_parent`, `a_subagent_file_alone_still_has_its_parent`; tv-adapters `schema_drift.rs`: `openclaw_subagent_run_is_its_own_session`; `harness_parity.rs`: `pi_durable_root_uses_the_file_stem_and_child_points_at_it` | Depth varies by provider; see each provider page. |
| Handoff lineage: a marker on line 1 of a session's first user-authored message becomes one `handoff` edge; anywhere else it is text. | tv-ingest `handoff_lineage.rs`: `marker_ingests_as_a_handoff_edge`, `re_ingesting_the_marker_does_not_duplicate_the_edge`, `a_marker_in_tool_output_file_content_or_a_later_message_is_not_a_handoff`, `a_marker_opening_the_first_user_message_is_a_handoff`, `a_resumed_read_does_not_promote_a_later_message_to_the_seed`, `an_un_ingested_origin_is_incompleteness_not_corruption`; `opencode_v2.rs`: `a_marker_behind_a_quote_is_not_a_seed`; tv-adapters `schema_drift.rs`: `openclaw_replay_marker_outside_the_first_user_prompt_is_ignored` | A user who pastes a marker as their own first message still creates a link. |
| `verify` separates hard failures from incompleteness. | tv-store `atomic_restore.rs`: `open_tool_half_is_incompleteness_not_verify_or_restore_failure`, `dangling_tool_refs_fail_verify_and_block_restore`; `verify`: `sqlite_hwm_middle_gap_is_hard_fail_without_native_manifest`; tv-ingest `derived_rebuild.rs`: `stale_search_index_is_reported_not_failed` | Not a certificate that nothing was missed; see [Limitations](limitations.md#what-verify-means). |

## Privacy and security

| Claim | Tests | Limits |
|---|---|---|
| Redaction runs before text reaches the search index or leaves in a pack, including inside JSON values, and fails closed. | tv-store `redact`: `secret_keys_match_in_every_case_style`, `a_secret_past_the_index_cap_never_reaches_the_index`, `every_rule_compiles`; `redaction_corpus.rs`: `every_rule_redacts_its_positive_cases`, `negative_cases_are_left_alone`, `property_prefixed_secrets_never_survive`, `strict_adds_high_entropy_detection`; tv-ingest `search.rs`: `fixture_text_is_searchable` | Best-effort: pattern-based. |
| Deletion by provenance redacts, survives rebuild and re-ingest, and cascades to handoff seeds. | tv-store `fault_injection.rs`: `delete_by_provenance_tombstones`, `delete_by_provenance_redacts_and_blocks_search_resurrection`, `tombstone_blocks_tool_resurrection_on_reingest`; `security`: `outbox_drain_keeps_a_blob_that_is_referenced_again`; tv-ingest `handoff_lineage.rs`: `deleting_an_origin_cascades_to_the_handoff_seed` | Never reaches native stores, backups, exports or packs. |
| Owner-only file modes. | tv-store `fault_injection.rs`: `encryption_key_and_vault_permissions` | Unix only. |
| Optional encryption of oversized records, with no plaintext copy in the database, an external key, and a pinned fingerprint. | tv-store `crypto`: `encrypted_oversized_record_leaves_no_plaintext_in_sqlite`, `verify_and_readers_open_sealed_rows_after_decrypt`, `key_fingerprint_mismatch_fails_closed`, `move_key_out_of_the_vault_keeps_data_readable`, `enabling_over_plaintext_blobs_verifies_and_reencrypt_seals_them`, `mixed_tv01_and_tv02_blobs_verify`; `keys`: `external_key_file_must_be_absolute_and_outside_vault`; tv-ingest `encryption_at_rest.rs`: `encrypted_ingest_keeps_no_plaintext_and_readers_decrypt`, `encrypted_sqlite_row_updated_in_place_keeps_no_plaintext`; tv-cli `encryption.rs`: `key_file_override_is_fingerprint_checked`, `existing_in_vault_key_moves_out_of_the_vault` | Records ≤ 64 KiB, metadata, derived data and opted-in search text stay plaintext ([ADR 0012](../adr/0012-encryption-at-rest.md)). |
| Atomic blob writes; a damaged blob is detected and repaired by re-ingest. | tv-store `security`: `truncated_blob_is_detected_and_repaired_on_reingest`, `gc_removes_stray_blob_temp_files` | |
| Support bundles carry no raw payloads. | tv-store `fault_injection.rs`: `support_bundle_has_no_raw_payload_field` | |
| Hostile paths are rejected. | tv-store `fault_injection.rs`: `hostile_inputs_detected`; `security`: `confine_rejects_escape`, `hostile_path_detection` | |

## Operations

| Claim | Tests | Limits |
|---|---|---|
| One writer at a time with a bounded wait; readers take no lock. | tv-store `vault_lock.rs`: `reader_succeeds_while_writer_holds_lock`, `writer_excludes_writer`, `busy_writer_waits_for_its_timeout_and_names_the_lock`, `reader_never_migrates_an_older_schema`; tv-cli `vault_lock.rs`: `read_commands_succeed_while_another_process_holds_the_lock`, `write_commands_exit_busy_while_another_process_holds_the_lock`, `context_pack_refresh_builds_the_pack_when_the_vault_is_busy` | A writer can delay another writer by up to `--lock-timeout`. |
| Backup and restore: restore verifies and reprojects before adopting, keeps the tree it replaces, and never loses the key. | tv-store `fault_injection.rs`: `backup_restore_roundtrip`; `atomic_restore.rs`: `restore_stages_verifies_and_adopts`, `restore_rejects_corrupt_backup_without_adopting`, `reproject_failure_leaves_existing_destination_untouched`, `restore_onto_existing_root_keeps_the_key_and_the_replaced_tree`, `restore_refuses_the_vault_running_it`, `restore_onto_a_destination_in_use_is_busy_and_moves_nothing`, `backup_includes_the_key_only_when_asked_and_restore_uses_it` | `scripts/rc-drills.sh` and `scripts/encrypted-backup-drill.sh` run the same against a built binary. |
| Enrollment: preview writes nothing; a killed or failed bootstrap stays resumable and completes on a clean `sync --enrolled`. | tv-cli `enroll`: `failed_pass_leaves_bootstrap_in_progress`, `clean_sync_enrolled_completes_a_resumed_bootstrap`, `failed_sync_enrolled_leaves_bootstrap_in_progress`, `launchd_plist_is_oneshot_without_keepalive`; `enroll.rs`: `preview_runs_while_a_writer_holds_the_lock_and_writes_nothing` | Unit installation is tested against a recorded command runner, not a live launchd or systemd. |
| The CLI surface, exit codes and environment variables match the reference docs. | tv-cli `docs_drift`: `every_command_and_flag_is_in_the_cli_reference`, `every_exit_code_is_in_the_exit_code_reference`, `every_trace_vault_env_var_is_documented`; `cli_surface.rs`: `usage_errors_exit_64_and_help_exits_0`, `ndjson_prints_one_compact_value_per_line` | |

## Context Pack contract

| Claim | Tests | Limits |
|---|---|---|
| Packs are deterministic and content-addressed. | tv-ingest `context_pack.rs`: `pack_id_is_content_addressed_and_deterministic`; `context_pack_contract.rs`: `golden_pack_is_deterministic_across_vaults`, `golden_pack_is_current` | `integrity` is unkeyed: corruption detection only. |
| Every pack the producer builds validates against the schema, which stays open for additive fields. | tv-ingest `context_pack_contract.rs`: `fixture_packs_conform_to_the_schema`, `validator_rejects_what_the_schema_forbids`, `schema_is_open_for_additive_fields`; tv-domain `context_pack_contract.rs`: `schema_trust_values_match_the_rust_enum`, `schema_version_matches_rust_constant` | |
| Nothing is dropped silently, and the primary origin is kept last. | tv-ingest `context_pack_contract.rs`: `unresolved_origin_selectors_are_recorded`, `budget_keeps_the_primary_origin_before_older_siblings`, `working_state_can_be_excluded_and_its_bytes_go_to_turns`; `context_pack.rs`: `tool_output_is_excluded_by_default_and_recorded`, `tiny_budget_records_elision_and_bounds_size` | |
| Harness-inserted user-role text is labelled `harness_injected`. | tv-ingest `context_pack_contract.rs`: `harness_injected_user_text_is_not_labelled_user` | Rendering by the trust label is the consumer's job. |

## Release

| Claim | Tests | Limits |
|---|---|---|
| Releases are built in CI, and `SHA256SUMS` is signed with keyless cosign tied to the release workflow and tag. | `scripts/test-release-tooling.sh` (version, tag and notes checks; archive file list); `.github/workflows/release.yml` | Locally built archives are unsigned. A maintainer publishes each draft release. |
| The dependency licences are permissive and advisories are checked. | `cargo deny check` in CI (`deny.toml`) | |
| macOS (Apple silicon) and Linux (x86_64) are supported. | The CI `test`, `macos` and `msrv` jobs | Windows is experimental: its CI job may fail. |

## Claimed without a dedicated test

- **Conservative dedup.** Identical content in different sessions is linked by
  a `same_content` correlation, never merged (`derive_correlations` in
  `crates/tv-store/src/derive.rs`).
- **Deterministic exports.** `export` orders its rows and derives the export id
  from the vault's counts.

## Not claimed

- Use as a sole archive of agent history.
- Tamper evidence: hashes are unkeyed.
- Protection from software running as the vault's user.
- Complete secret detection.
- Invoice-grade usage and cost.
- A long, measured live soak.
