# Example 1: Session Uptime & Stats (Rust WASM)

A complete Rust WebAssembly (`wasm32-unknown-unknown`) plugin built with `pawsh-plugin-sdk` targeting Pawsh's `wasmi` ABI v2 runtime.

## Build

```bash
rustup target add wasm32-unknown-unknown
cd examples/plugins/rust-wasm-uptime
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/pawsh_example_wasm_uptime.wasm plugin.wasm
```

## Capabilities Requested

- `COMMAND_PALETTE`: Registers `ext.uptime.summary` and `ext.uptime.reset`.
- `STATUS_BAR`: Displays active session & completed command counters.
- `SESSION_EVENTS`: Listens to `session_opened`, `session_closed`, and `command_finished`.
- `DECLARATIVE_UI`: Renders a live activity dashboard panel in Pawsh's right drawer.
