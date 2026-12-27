# Security Policy

Security is a foundational design goal of **Pawsh**—as a terminal emulator and multi-protocol remote workstation handling SSH keys, credentials, RDP/VNC sessions, and sandboxed plugins, we take every vulnerability report seriously.

---

## 1. Supported Versions

| Version | Supported | Notes |
| :--- | :---: | :--- |
| **2.0.x** | :white_check_mark: | Active security fixes and maintenance. |
| **1.x** | :x: | End of life; please upgrade to **2.0.0** ([Migration Guide](docs/migration-2.0.md)). |

---

## 2. Reporting a Vulnerability

**Please do NOT report security vulnerabilities via public GitHub issues, pull requests, or discussions.**

Report vulnerabilities privately through **GitHub Security Advisories**:

- **Private Advisory Form:** [https://github.com/laolarou726/Pawsh/security/advisories/new](https://github.com/laolarou726/Pawsh/security/advisories/new)

### What to Include

- Affected Pawsh version, OS/architecture, and install method (e.g., Homebrew, Winget, AppImage, Flatpak, source build).
- Component or protocol affected (e.g., VT/OSC parser, SSH/SFTP, RDP/VNC, ZMODEM/`trzsz`, `wasmi`/Lua plugin sandbox, Cloud Sync, IPC, updater).
- Clear step-by-step reproduction instructions, minimal PoC input/config (if applicable), and assessed security impact.

### Response & Disclosure SLA

- **Acknowledgement:** Within **72 hours** of submission.
- **Initial Triage & Severity Assessment:** Within **7 calendar days**.
- **Fix & Coordinated Disclosure:** We work with reporters on a coordinated fix and release timeline (typically 14–45 days depending on severity) before publishing a security advisory and CVE/GHSA credit (unless anonymity is requested).

### Scope

- **In Scope:** Memory safety or panic DoS in VT/OSC/graphics/transfer/RFB/RDP/SSH parsers, command-injection or escape bugs, credential leakage to disk/logs/AI/exports, plugin sandbox escapes (`wasmi`/Lua capabilities, SSRF, symlink jail bypass), workspace trust bypasses, Cloud Sync cryptography/Team Vault role enforcement bypasses, local IPC auth bypasses, and updater integrity bypasses.
- **Out of Scope:** Third-party external plugins authored outside this repository (report to the plugin's author; sandbox escapes in Pawsh's host runtime *are* in scope), social engineering, vulnerabilities requiring physical root/administrator compromise of the user's own host machine, or user-approved legacy/cleartext modes explicitly opted into via Pawsh's confirmation prompts (e.g., legacy SSH compatibility toggle, VNC cleartext confirmation modal).

---

## 3. Pawsh Security Architecture & Posture

### Secrets, Credentials & Data Protection

- **OS Keychain-Only Storage:** SSH passwords, private-key passphrases, TOTP seeds, proxy credentials, RD Gateway passwords, webhook/push tokens, and optional AI API keys are stored exclusively in native OS vaults (**Apple Keychain**, **Windows Hello & Credential Manager**, **Linux Secret Service** via pure-Rust `oo7`)—never written in plaintext to `config.toml` or host JSON files. Sensitive in-memory buffers are cleared via `zeroize`.
- **Shared Secret Redaction (`SecretRedactor`):** `pawsh_core::redaction::SecretRedactor` scrubs API keys, bearer tokens, private-key PEM blocks, passwords, and custom user denylist patterns before data reaches AI providers, session recordings/transcripts, `redb` command history, remote push notifications, or exported settings `.zip` bundles.

### Execution Guards & Trust Boundaries

- **No AI Auto-Execution:** The optional BYOK AI Assistant (`pawsh.ai`) is **off by default**, never auto-executes commands, classifies shell commands across 4 hazard tiers with `PROD`/`STAGING` double-confirmation, enforces `O_NOFOLLOW`/64 KiB read caps in Agent mode with a `0o600` rotating JSONL audit log, and gates the opt-in `pawsh mcp` local IPC server behind a timed default-deny approval modal.
- **SHA-256 Workspace Trust:** Per-repository `.pawsh/workspace.toml` files (256 KiB cap, canonical symlink jail) require explicit user approval pinned by SHA-256 digest in a `0o600` trust registry (`workspace_trust.json`) before executing startup commands or injecting environment variables, automatically re-prompting if the file changes.
- **Environment Isolation & Paste Safety:** Multi-line paste preview dialogs, visual `PROD`/`STAGING`/`DEV` isolation, and synchronous `ON_COMMAND_INTERCEPT` guards protect interactive input, Command Block reruns, Runbooks, Snippets host-group runs, and History execution.

### Cryptography & Cloud Sync 2.0

- **Zero-Knowledge Personal Sync:** End-to-end encryption using pure-Rust **Argon2id + HKDF-SHA256 + `ring` AEAD** before uploading to GitHub Gist, WebDAV, S3, or synced folders.
- **Ed25519 Signed Team Vaults:** Per-member OS-keychain Ed25519 push signatures verified against a hash-chained monotonic `SignedMemberManifest` enforce Owner/Admin/Editor/Viewer roles cryptographically, supporting member key rotation, revocation, and a tamper-evident Team Audit Trail.

### Sandboxed External Plugins (`wasmi` 2.0 & Lua)

- **Deterministic Metering & Isolation:** Pure-Rust **`wasmi` 2.0** (fuel metering + `StoreLimits` memory/table caps) and hardened pure-Rust Lua VM run inside panic-isolated boundaries with zero native shared-library loading.
- **Explicit Capabilities & Signing:** Users approve each requested capability (`TERMINAL_READ`, env-isolation-safe `TERMINAL_WRITE`, `SESSION_EVENTS`, `DECLARATIVE_UI`, `STATUS_BAR`, `COMMAND_PALETTE`, HTTPS-only SSRF-guarded `NETWORK_IO` with per-hop redirect checks, canonicalized symlink-safe `FILESYSTEM_READ`). Optional Ed25519 signatures (`pawsh-plugin-sig-v2`) bind manifest permissions and entrypoint bytes.

### Remote Protocol Hardening

- **SSH / X11 / SFTP:** Pure-Rust `russh` + `ring` with strict modern algorithm defaults, `@revoked` `known_hosts` enforcement, constant-time X11 fake-cookie validation (`ForwardX11Trusted`/`ForwardX11Timeout`), and pure-Rust CTAP2 HID FIDO2.
- **RDP & VNC:** Pure-Rust IronRDP with `O_NOFOLLOW` fd-pinned `rdpdr` drive redirection path jails and `rustls` RD Gateway; VNC prefers TLS VeNCrypt and gates cleartext auth behind timed confirmation modals.

### Supply Chain, Fuzzing & Release Integrity

- **Pure-Rust Governance:** `deny.toml` (`cargo deny check --all-features`) bans OpenSSL, libssh2, libcurl, libdbus, OpenH264, wildcard dependencies, and non-crates.io sources, paired with weekly `.github/dependabot.yml` updates.
- **Continuous Fuzzing & Property Testing:** 8 libFuzzer targets in `fuzz/` (VT/OSC/DCS/APC, OSC 133, inline graphics, plugin loaders, SSH config/known_hosts/importers, RFB/VNC PDUs, RDP PDUs, ZMODEM/`trzsz` decoders) run nightly in [`.github/workflows/fuzz-nightly.yml`](.github/workflows/fuzz-nightly.yml) plus stable corpus replay and `proptest` suites on every PR.
- **Release Integrity Status:** Every official download enforces HTTPS-only GitHub Releases URLs, redirect validation, mandatory **SHA-256 verification** (`release-manifest.json` / `SHA256SUMS.txt`), and **post-update health-check rollback**. Prebuilt binaries are currently **unsigned / ad-hoc builds** (macOS Developer ID notarization, Windows Authenticode, and minisign release signing are not yet active; see [`docs/packaging.md`](docs/packaging.md)).
