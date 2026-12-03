//! Integration tests that exercise `NbClient` end-to-end against a
//! real `nb` CLI. Each module covers a single regression concern and
//! uses the `NbTestEnv` fixture from `nb_api::testing` for hermetic
//! isolation.
//!
//! The `qa` workflow installs `nb` (pinned to the `7.24.0` tag)
//! before running `cargo test`; these tests assume `nb` resolves
//! on `PATH`.

mod common;
mod cross_process;
mod duplicate_title;
mod edit_mode_required;
mod eol_model;
mod git_env_scrub;
mod native_import;
mod native_lifecycle;
mod native_lifecycle_hardening;
mod native_lifecycle_isolation;
mod native_lists;
mod native_nbrc;
mod native_reads;
mod native_reads_guard;
mod native_reads_support;
mod native_reads_tripwire;
mod note_identity;
mod show_line_wrap;
mod show_probe;
mod subcommand_collision;
mod tasks_tags;
mod transaction;
mod transaction_pinning;

#[cfg(feature = "testing-tokio")]
#[path = "async_helpers.rs"]
mod async_helpers_under_testing_tokio;
