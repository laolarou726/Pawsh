//! Core library modules of `pawsh-app` exposed for the `pawsh` binary, headless
//! benchmarks (`benches/render_prep_bench.rs`), and unit/integration tests.
//!
//! Zero compile-time coupling to `pawsh-ssh` or any `pawsh-plugin-*` crate when built
//! with `--no-default-features`.

pub mod bootstrap;
pub mod cli;
pub mod core_settings;
pub mod crash_handler;
pub mod desktop_pane;
pub mod i18n;
pub mod ipc;
pub mod logging_init;
pub mod mcp_server;
pub mod oobe;
pub mod power_monitor;
pub mod release_notes;
pub mod session_manager;
pub mod terminal_pane;
pub mod updater;
pub mod workbench;
pub mod workspace_hub;
