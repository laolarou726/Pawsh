## Summary

<!-- Briefly describe what this PR changes and why. Link any related issues (e.g., Fixes #123). -->

## Type of Change

- [ ] Bug fix
- [ ] New feature / enhancement
- [ ] Refactor / performance / engineering
- [ ] Documentation / localization / community

## Checklist

- [ ] **Pure Rust & Supply Chain:** Zero OpenSSL, libssh2, libdbus, CMake, OpenH264, or native C VM deps (`cargo deny check --all-features` passes).
- [ ] **Architecture Layering:** Respects the strict 5-layer DAG (`docs/architecture.md`) with zero cross-plugin dependencies and zero `gpui` deps in Layers 0–1.
- [ ] **Core-Only Build:** `cargo lint-core` and `cargo test-core` (`--no-default-features`) pass cleanly.
- [ ] **Hot-Disable & Zero Idle Overhead:** Any plugin additions tear down tasks, timers, tunnels, observers, and services cleanly on `deactivate()`.
- [ ] **Bilingual / Localization:** All user-facing strings use Fluent (`.ftl`) with both `en` and `zh-CN` translations (no hardcoded English UI copy).
- [ ] **Accessibility & Visual Polish:** Keyboard-navigable, modal focus-trapped, legible at `0.75x–2.0x` UI scale, verified across High-Contrast themes, and honors OS Reduced Motion (`docs/accessibility.md`).
- [ ] **Quality Gates & Tests:** `cargo fmt --all -- --check`, `cargo lint`, `cargo nextest run --workspace`, `cargo test --doc --workspace`, `python3 scripts/check-i18n-keys.py`, and `python3 scripts/check-docs-counts.py` pass (and `assets/schema/config.schema.json` regenerated if `AppConfig` changed).
- [ ] **Changelog:** Updated `CHANGELOG.md` and `CHANGELOG_CN.md` under `## [Unreleased]` (if user-visible).
