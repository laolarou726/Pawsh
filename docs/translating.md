# Translating Pawsh (Project Fluent `.ftl` Guide)

Pawsh uses **[Project Fluent](https://projectfluent.org/)** (`.ftl` resource files powered by pure-Rust `fluent-bundle` and `unic-langid`) for all user-visible strings across Core, Workbench, Preferences, OOBE, Accessibility, and all built-in plugins.

Adding a new language requires **zero changes to Rust `Locale` enums**—you only need to add `<lang>/` folders containing `.ftl` files.

---

## 1. Directory Layout

Every crate and built-in plugin stores its translations directly under its own `locales/<bcp47-tag>/` directory:

```text
crates/
├── pawsh-core/locales/
│   ├── en/core.ftl
│   └── zh-CN/core.ftl
├── pawsh-ui/locales/
│   ├── en/a11y.ftl
│   └── zh-CN/a11y.ftl
├── pawsh-ssh/locales/
│   ├── en/ssh_notice.ftl
│   └── zh-CN/ssh_notice.ftl
└── pawsh-app/locales/
    ├── en/
    │   ├── commands.ftl
    │   ├── desktop.ftl
    │   ├── external_plugins.ftl
    │   ├── oobe.ftl
    │   ├── settings.ftl
    │   └── workbench.ftl
    └── zh-CN/
        └── ...

plugins/
└── pawsh-plugin-<name>/locales/
    ├── en/
    │   ├── <namespace>.ftl
    │   └── cmd.ftl
    └── zh-CN/
        ├── <namespace>.ftl
        └── cmd.ftl
```

- **`en/`** is the canonical source of truth. Every key declared in Rust (`define_catalog!`) is verified at compile time against `locales/en/<catalog>.ftl`.
- Locale folder names must be valid **BCP-47 language identifiers** (e.g. `en`, `zh-CN`, `zh-TW`, `ja`, `ko`, `de`, `fr`, `es`, `pt-BR`).
- Message IDs map 1:1 from Pawsh's dot-separated keys by replacing `.` with `-` (for example, `core.status.reconnecting` → `core-status-reconnecting`).

---

## 2. Fluent `.ftl` Syntax Basics

### Simple Messages & Comments

```ftl
# Section comment for translators
core-preferences = Preferences
core-action-save = Save
```

### Variables (`{ $name }`)

Preserve variable names **exactly** as written in `en` (do not translate the `$variable` identifier):

```ftl
# en
core-status-reconnecting = Reconnecting (#{ $attempt })…

# zh-CN
core-status-reconnecting = 正在重连 (#{ $attempt })…
```

> **Note**: Pawsh runs `fluent-bundle` with `use_isolating(false)` so invisible Unicode bidi isolate characters (`\u{2068}` / `\u{2069}`) are not injected into terminal chrome or fixed-width labels.

### Plurals & Selectors

Use Fluent select expressions (`{ $count -> ... }`) with CLDR plural categories (`[one]`, `[few]`, `[many]`, `*[other]`) or exact numeric matches (`[0]`, `[1]`). Every selector must mark one default variant with `*`:

```ftl
# en (distinguishes singular/plural)
shortcuts_hud-hud-count_badge =
    { $n ->
        [one] { $n } shortcut
       *[other] { $n } shortcuts
    }

# zh-CN (no grammatical plural needed)
shortcuts_hud-hud-count_badge = { $n } 项快捷键
```

Exact zero handling:

```ftl
core-status-mode =
    { $theme } · { $count ->
        [0] Core Mode
        [one] { $count } plugin active
       *[other] { $count } plugins active
    }
```

### Platform-Specific Strings (`PLATFORM()`)

Pawsh exposes a built-in `PLATFORM()` function returning `macos`, `windows`, `linux`, or `other`:

```ftl
core-pane-link-hint_mod_click_open =
    { PLATFORM() ->
        [macos] ⌘+Click to open
       *[other] Ctrl+Click to open
    }
```

### Literal Curly Braces

In Fluent, `{` and `}` start/end placeables. To display literal braces (such as snippet template syntax `{{var}}`), quote them inside a string literal placeable:

```ftl
runbooks-template-hint = Command template (supports { "{{" }var|prompt|default{ "}}" })
```

---

## 3. Adding a New Language

1. **Choose a canonical BCP-47 tag** (e.g. `ja`, `ko`, `de`, `fr`, `zh-TW`).
2. **Copy every `en/*.ftl` file** into a sibling `<lang>/` folder under each `crates/*/locales/` and `plugins/*/locales/` directory (or start with `crates/pawsh-core/locales/<lang>/` and `crates/pawsh-app/locales/<lang>/`—untranslated keys fall back automatically to English!).
3. **Optional custom endonym (`locale.toml`)**:
   Pawsh already knows native display names (endonyms) for common BCP-47 tags (`en`, `zh-CN`, `zh-TW`, `ja`, `ko`, `de`, `fr`, `es`, `pt-BR`, `it`, `ru`, `nl`, `pl`, `tr`, `vi`, `uk`, `ar`, `sv`). For any other language—or to customize the display label—add an optional `locale.toml` inside your `<lang>/` folder:

   ```toml
   native_name = "Català"
   ```

4. **Rebuild or load at runtime**:
   - **Compile-time discovery**: `define_catalog!` automatically discovers every `<lang>/<catalog>.ftl` folder under `locales/`, embeds it into the binary, and exposes it to `Locale::available()`.
   - **Runtime discovery**: External locale packs can also be loaded via `I18nRegistry::load_locales_from_dir(owner, dir, true)` with zero Rust code changes.
   - **UI Language Selector**: Preferences → Terminal → Interface Language and the OOBE welcome wizard iterate over `Locale::available()` dynamically, displaying each locale's native endonym automatically.
   - **`config.toml`**: Users can select any valid BCP-47 tag directly under `[ui]`:

     ```toml
     [ui]
     locale = "ja"
     ```

---

## 4. Runtime Fallback Chain

Pawsh resolves keys dynamically using `unic-langid` BCP-47 subtag fallback chains:

```text
zh-Hant-TW  →  zh-Hant  →  zh  →  en
zh-HK       →  zh       →  en
fr-CA       →  fr       →  en
ja          →  en
```

If a key is missing in the active locale (or in an intermediate regional tag), Pawsh walks down the chain and falls back cleanly to English (`en`)—the UI never renders blank labels or panics on missing translations.

---

## 5. Validating Translations Locally

Before opening a pull request, run both the CI i18n checker and the Rust test suite:

```bash
# 1. Check Fluent syntax, duplicate IDs, missing keys, and $var placeholder parity across all crates & plugins
python3 scripts/check-i18n-keys.py

# For an in-progress community language where some keys are not yet translated:
python3 scripts/check-i18n-keys.py --allow-incomplete ja

# 2. Run the checker's own unit tests
python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

# 3. Run Pawsh's i18n runtime & catalog integrity tests
cargo test -p pawsh-core i18n
```

### Compile-Time Verification (for Developers Adding Keys)

When adding a new UI string in Rust:
1. Add the message to `locales/en/<catalog>.ftl` and `locales/zh-CN/<catalog>.ftl`.
2. Declare the variant in the corresponding `define_catalog!` block (with `(fn ctor(arg1, arg2))` if the message uses `{ $arg1 }` / `{ $arg2 }`).
3. If the English `.ftl` file is missing the key, has a syntax error, or has mismatched `$variable` names, **`pawsh-i18n-macros` rejects the build at compile time** with an exact diagnostic pointing to the Rust variant.
