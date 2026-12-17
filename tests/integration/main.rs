//! Hermetic integration tests for `NbClient` end-to-end behavior.
//! Each module covers a single regression concern and uses the
//! `NbTestEnv` fixture from `nb_api::testing` for hermetic
//! isolation.
//!
//! The default suite spawns no `nb`: fixtures build on
//! `NbTestEnv::new_hermetic()` (git only), and the dead-`nb`
//! tripwires prove zero spawn attempts. The seven `oracle_*`
//! comparisons (plus three `live_nb_*` harness smoke checks) are
//! `#[ignore]`-gated opt-ins that need a real `nb` — see
//! `tests/integration/README.md` for the inventory and the
//! extended-profile command.
//!
//! The `qa` workflow installs `nb` (pinned to the `7.24.0` tag)
//! before running `cargo test` for those opt-in suites.

mod common;
mod cross_process;
mod duplicate_title;
mod edit_mode_required;
mod eol_model;
mod git_env_scrub;
mod live_pandoc_convert;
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
mod signing_policy;
mod subcommand_collision;
mod task_entry_listing;
mod tasks_tags;
mod transaction;
mod transaction_pinning;
mod url_import;

#[cfg(feature = "testing-tokio")]
#[path = "async_helpers.rs"]
mod async_helpers_under_testing_tokio;
