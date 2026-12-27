# Pawsh 外部插件开发指南（API v2）

Pawsh 提供 **100% 纯 Rust 沙箱化外部插件平台**，原生支持完整规范的 **WebAssembly（`.wasm`，基于 `wasmi` 2.0）** 与零编译 **Lua（`.lua`）** 插件，并内置用户显式授权的 **能力与权限模型**、可选 **Ed25519 数字签名校验**、实时 **热重载**，以及位于 **设置 → 插件** 的 **外部插件浏览器**。

---

## 1. 架构与安全模型

每个外部插件存放在 `<pawsh_config_dir>/plugins/external/<plugin_dir>/` 目录下，包含 `plugin.toml` 清单与 `.wasm` 或 `.lua` 入口文件。

| 安全层 | 保障机制 |
|---|---|
| **零 C / CMake / OpenSSL** | `wasmi` 2.0（WASM）与 Pawsh Lua 虚拟机均为 100% 纯 Rust 实现。绝不引入 C 工具链、OpenSSL，也绝不加载原生动态库（`.dll`/`.so`/`.dylib`）。 |
| **指令燃料计量（Fuel）** | 每次 WASM/Lua 调用均分配有限燃料预算（`max_fuel`，默认 `500,000`，硬上限 `10,000,000`）。死循环会精准触发 `RuntimeError::FuelExhausted` 陷阱，绝不卡死 GPUI 主线程。 |
| **内存与表上限** | `wasmi::StoreLimits` 强制限制线性内存增长（`max_memory_pages`，默认 16 页 = `1 MiB`，硬上限 64 页 = `4 MiB`）、表元素数（`4,096`）、实例数（`2`）与调用递归深度（硬上限 `128`）。 |
| **故障与 Panic 隔离** | 所有加载、命令调用与事件分发均包裹在 `std::panic::catch_unwind` 中。单个插件故障或越权仅标记其自身为 `Faulted`，不影响其他插件与终端会话。 |
| **显式权限审批与实时开关** | 安装前用户需审查并批准所有申请的能力、域名白名单与目录白名单；安装后可在 **设置 → 插件** 中实时开关每项权限。 |
| **环境隔离保护** | `TERMINAL_WRITE` 绝不绕过 Pawsh 环境隔离保护（`PROD` / `STAGING` 会话拒绝插件自动写入）。`TERMINAL_READ` 强制限制最多读取 200 行并执行敏感凭据脱敏。 |

---

## 2. 运行时引擎说明

### 2.1 WebAssembly 运行时（`wasmi` 2.0）

Pawsh 采用纯 Rust **`wasmi` 2.0**（`default-features = false, features = ["stable", "std", "validate", "auto-dispatch"]`）：
- 启用 **`Config::consume_fuel(true)`** 与 **`CompilationMode::Eager`**，确保首次与后续调用的燃料扣减完全一致且确定。
- 启用 **`StoreLimitsBuilder`** + `trap_on_grow_failure(true)`，防止恶意模块通过 `memory.grow` 或 `table.grow` 造成 OOM。
- 完整支持 WebAssembly 2.0 特性（`multi-value`、`bulk-memory`、`mutable-global`、`sign-extension`、`saturating-float-to-int`、`reference-types`、`tail-call`），直接兼容标准 `rustc --target wasm32-unknown-unknown`、`clang --target=wasm32` 与 `tinygo build -target=wasm-unknown` 产物。

### 2.2 Lua 运行时工程评估（`piccolo` vs `mlua` vs 加固纯 Rust `lua_vm`）

我们对三种嵌入式 Lua 方案进行了完整评估：

| 候选方案 | 是否 100% 纯 Rust | 标准库完备度 | `Send + Sync` 多线程宿主 | 燃料与资源上限 | 工程结论 |
|---|---|---|---|---|---|
| **`mlua`**（Lua 5.4 / Luau） | **否**（通过 `cc`/`cmake` 编译捆绑 C Lua 5.4 或 C++ Luau） | 完整 | 是（需开启 `send`） | 指令钩子 | **否决** — 违反 Pawsh 跨 6 个 CI 目标严格零 C/C++/CMake 策略。 |
| **`piccolo` 0.3.3** | 是（内部依赖 `gc-arena` 与 `hashbrown::raw` unsafe） | **不完整** — 根据 `piccolo` 官方 `COMPATIBILITY.md`，`tonumber`、`string.find`、`string.format`、`string.gsub`、`string.rep`、`table.insert`、`table.remove`、`table.concat`、`table.sort` 均尚未实现 | **否**（`gc_arena::Arena` 为 `!Send + !Sync`） | 是（`Executor::step`） | **暂不采用** — 仍处于实验性 pre-1.0 阶段，缺少插件常用的关键标准库函数，且 `!Send` Arena 无法直接放入 Pawsh 的多线程 `Arc<RwLock<HostInner>>`。 |
| **加固纯 Rust `lua_vm`** | **是（100% 安全 Rust，零 `unsafe`）** | 完备插件标准库（`tonumber`、`string.*`、`table.*`、`math.*`、`json.*`、`pairs`/`ipairs`、闭包；完全移除 `os`/`io`/`package`/`debug`） | **是（`Send + Sync`）** | 精确指令燃料、`max_call_depth`、`max_table_entries`、`max_string_bytes`，`pcall` 不可吞掉权限/燃料错误 | **采用** — 拆分为多个 `< 1,150` 行子模块（`lexer`、`parser`、`eval`、`builtins`、`mod`），完整支持全部 P6.1 宿主能力。 |

---

## 3. 清单规范（`plugin.toml`，API v2）

```toml
id = "com.example.my_plugin"
name = "我的插件"
version = "1.0.0"
api_version = 2
min_pawsh_version = "1.10.0"
description = "显示在 设置 -> 插件 中的简短说明"
author = "开发者名称"
category = "utility"          # transport | layout | appearance | chrome | navigation | utility
runtime = "wasm"              # "wasm" 或 "lua"（可选，默认按入口后缀推断）
entry = "plugin.wasm"         # 插件目录内相对路径，严禁 ".." 穿越
capabilities = [
    "COMMAND_PALETTE",
    "STATUS_BAR",
    "SESSION_EVENTS",
    "DECLARATIVE_UI",
]
max_fuel = 500000             # 限制在 [1_000, 10_000_000]
max_memory_pages = 16         # 限制在 [1, 64]（每页 64 KiB，上限 4 MiB）

[permissions]
allowed_domains = ["api.github.com", "*.example.com"]
allowed_paths = ["~/.config/my-tool"]
```

### 版本兼容性校验
- **`api_version`**：必须为 `2`。不匹配的插件在安装和加载时均会直接拒绝，并提示清晰的中英双语错误信息。
- **`min_pawsh_version`**：严格使用 `semver::Version` 校验；若当前 Pawsh 版本低于插件最低要求，将阻止安装与激活。

---

## 4. 能力与权限清单

所有能力均为**显式申请、安装前用户确认、安装后实时可切换**：

| 能力标识 | 风险等级 | 解锁的宿主 API | 安全约束 |
|---|---|---|---|
| `COMMAND_PALETTE` | 低 | `register_command` | 注册命令面板条目，命令在燃料与 Panic 沙箱中执行。 |
| `STATUS_BAR` | 低 | `set_status_segment` | 贡献状态栏条目（文本、图标、色调、提示与点击命令）。 |
| `DECLARATIVE_UI` | 低 | `set_declarative_panel` / `pawsh.set_panel` | 严格校验节点树（最大嵌套 8 层、最多 256 节点、单文本 4 KiB），原生使用 Pawsh GPUI 令牌、`DensityMetrics`、`ui_rem` 与全部 4 套高对比度主题渲染。 |
| `SESSION_EVENTS` | 中 | `on_session_event` | 订阅 `session_opened`、`session_closed`、`session_focused`、`session_title_changed`、`session_bell`、`cwd_changed`、`command_finished`。 |
| `TERMINAL_READ` | 中 | `terminal_read_scrollback` / `pawsh.terminal_read` | 单次上限 200 行，并强制执行敏感信息脱敏。 |
| `TERMINAL_WRITE` | 高 | `terminal_write` / `pawsh.terminal_write` | 单次上限 4 KiB，且**严禁向 `PROD`/`STAGING` 环境隔离会话写入**。 |
| `NETWORK_IO` | 高 | `http_request` / `pawsh.http_request` | 纯 Rust `reqwest`（`rustls` + `ring`），**仅允许 HTTPS**，严格校验用户批准的域名白名单，`Policy::none()` 逐跳校验重定向防 SSRF，10 秒超时、2 MiB 响应上限，在后台线程执行不阻塞 UI。 |
| `FILESYSTEM_READ` | 高 | `fs_read_file` / `pawsh.fs_read` | 路径规范化（`canonicalize`）沙箱监狱，拒绝 `../`、NUL 字节、非常规文件以及**符号链接越狱**；单文件上限 2 MiB。 |

---

## 5. WIT 契约与稳定线性内存 WASM ABI

正式 WIT 定义位于 [`crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit`](../crates/pawsh-plugin-sdk/wit/pawsh-plugin.wit)。任意支持 `wasm32` 的语言（Rust、C/Clang、TinyGo、Zig、AssemblyScript）均可直接对接以下稳定 ABI：

- **导出符号**：`memory`、`pawsh_plugin_abi_version() -> i32`（返回 `2`）、`pawsh_alloc(size) -> i32`、`pawsh_dealloc(ptr, size)`、`pawsh_init() -> i32`、`pawsh_handle_event(ptr, len) -> i32`、`pawsh_command(cmd_ptr, cmd_len, args_ptr, args_len) -> i32`、`pawsh_render_panel(panel_ptr, panel_len) -> i32`。
- **`"pawsh"` 宿主导入**：`log`、`register_command`、`register_keybinding`、`set_status_segment`、`add_highlight_rule`、`register_quick_connect`、`on_session_event`、`define_setting`、`emit_toast`、`set_declarative_panel`、`terminal_read_scrollback`、`terminal_write`、`http_request`、`fs_read_file`、`read_event_json`、`write_result_json`、`i18n_locale`、`i18n_t`、`i18n_register`、`kv_get`、`kv_set`。

---

## 6. 使用 `pawsh-plugin-sdk` 与 `cargo-generate` 快速开始

```bash
cargo install cargo-generate
cargo generate --path templates/pawsh-plugin-template --name my-plugin
cd my-plugin
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/my_plugin.wasm plugin.wasm
```

实现 `PawshGuestPlugin` 并调用 `export_plugin!(MyPlugin);` 即可自动生成全部 ABI v2 导出符号，并自带本机 `cargo test` 存根。

---

## 7. 三个完整示例插件

1. **[`examples/plugins/rust-wasm-uptime/`](../examples/plugins/rust-wasm-uptime/)** — Rust WASM 插件（基于 `pawsh-plugin-sdk`），实时统计活动会话数与命令执行次数，展示状态栏徽章、命令面板命令与声明式右侧抽屉仪表盘。
2. **[`examples/plugins/lua-quick-notes/`](../examples/plugins/lua-quick-notes/)** — 零编译 Lua 插件，演示声明式抽屉表单/列表/按钮/徽章、命令面板、状态栏计数、Toast 通知与 `session_opened` / `cwd_changed` 事件钩子。
3. **[`examples/plugins/tinygo-env-badge/`](../examples/plugins/tinygo-env-badge/)** — TinyGo WebAssembly 多语言示例（`tinygo build -target=wasm-unknown`），通过 `//go:wasmimport pawsh ...` 直接对接线性内存 ABI，根据会话上下文展示 `PROD` / `STAGING` / `DEV` 环境徽章。

---

## 8. 可选 Ed25519 数字签名与验证

Pawsh 使用 `ring::signature::ED25519` 对域隔离的规范化 SHA-256 摘要（覆盖 `id`、`version`、`api_version`、`min_pawsh_version`、排序后的 `capabilities`、`allowed_domains`、`allowed_paths`、`entry` 及入口字节）进行校验，任何权限膨胀或清单篡改都会直接导致验签失败。支持在 `plugin.toml` 中内嵌 `[signature]` 或附带独立 `plugin.sig` 文件：

```toml
[signature]
key_id = "pawsh-community-2026"
public_key_hex = "<64位十六进制 Ed25519 公钥>"
signature = "<128位十六进制或 Base64 Ed25519 签名>"
```

- **已验证签名（Verified Signature）**：签名有效且公钥位于受信密钥环中，安装审批弹窗显示绿色验证徽章。
- **未签名（Unsigned）**：无签名时显示黄色提示徽章，用户可自行审查权限后决定是否安装。
- **签名无效或被篡改**：直接硬拒绝安装与加载，绝不执行插件代码。

---

## 9. 发布至 GitHub 插件索引 JSON

将 `plugins-index.json`（`schema_version: 1`）托管至 GitHub（如 `raw.githubusercontent.com/<org>/<repo>/main/plugins-index.json`），并在 **设置 → 插件 → 外部插件浏览器** 中配置索引 URL：

```json
{
  "schema_version": 1,
  "generated_at": "2026-12-27T00:00:00Z",
  "plugins": [
    {
      "id": "com.example.my_plugin",
      "name": "My Awesome Plugin",
      "version": "1.0.0",
      "api_version": 2,
      "min_pawsh_version": "1.10.0",
      "description": "Tracks build status in Pawsh",
      "description_zh_cn": "在 Pawsh 中跟踪构建状态",
      "author": "Community",
      "runtime": "wasm",
      "capabilities": ["COMMAND_PALETTE", "STATUS_BAR", "NETWORK_IO"],
      "allowed_domains": ["api.github.com"],
      "allowed_paths": [],
      "download_url": "https://github.com/example/my-plugin/releases/download/v1.0.0/my-plugin.zip",
      "sha256": "<64位小写 SHA-256 校验和>"
    }
  ]
}
```

用户即可一键浏览目录、检查 `api_version` 与签名状态、审批权限、安装、更新、实时切换权限以及卸载外部插件。
