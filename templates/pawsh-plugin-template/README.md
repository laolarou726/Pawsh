# Pawsh External Plugin Template (`cargo-generate`)

Generate a new sandboxed Rust WebAssembly plugin for Pawsh (ABI v2):

```bash
cargo generate --path templates/pawsh-plugin-template --name my-pawsh-plugin
```

## Build

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/{{crate_name}}.wasm plugin.wasm
```

## Install in Pawsh

- Open **Preferences → Plugins → External Plugins → Install Local / URL** and point to this folder or a `.zip` containing `plugin.toml` and `plugin.wasm`.
- Or copy `plugin.toml` and `plugin.wasm` into `<pawsh_config_dir>/plugins/external/{{crate_name}}/` for live hot-reload.

See [`docs/plugin-dev-guide.md`](../../docs/plugin-dev-guide.md) for the complete WIT contract, capabilities reference, and optional Ed25519 signing instructions.
