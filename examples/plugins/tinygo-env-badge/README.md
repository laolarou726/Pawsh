# Example 3: Environment Badge (TinyGo WASM)

A complete polyglot WebAssembly external plugin written in Go and compiled with **TinyGo** to target Pawsh's stable linear-memory ABI v2 (`wasmi` 2.0).

## Build

Install [TinyGo](https://tinygo.org/) (`>= 0.32`), then build the standalone WebAssembly module:

```bash
cd examples/plugins/tinygo-env-badge
tinygo build -target=wasm-unknown -no-debug -o plugin.wasm .
```

## Install in Pawsh

1. Copy `plugin.toml` and `plugin.wasm` into `<pawsh_config_dir>/plugins/external/tinygo-env-badge/`, or zip both files and install via **Preferences → Plugins → External Plugins → Install Local**.
2. Review and approve the requested capabilities (`COMMAND_PALETTE`, `STATUS_BAR`, `SESSION_EVENTS`, `DECLARATIVE_UI`) in the Install & Permission Approval Modal.
