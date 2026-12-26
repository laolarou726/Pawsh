//! Cross-platform local terminal profile discovery.
//!
//! On Windows, reads Windows Terminal `settings.json` (JSONC) and fragment extensions,
//! expanding `%VAR%` environment variables, deduplicating stale Visual Studio / WSL entries,
//! and safely splitting PowerShell `-Command` and `cmd.exe /K` command lines for `portable-pty`.
//! Falls back to detecting installed shells (PowerShell 7, Windows PowerShell, Command Prompt,
//! Git Bash, Visual Studio Developer shells, and WSL distributions) when Windows Terminal is absent.
//!
//! On Unix-like systems, discovers `$SHELL` and shells listed in `/etc/shells`.

use parking_lot::RwLock;
use pawsh_core::{AppearanceOverrides, LocalShellConfig, SessionTarget};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

/// Process-wide cache lifetime for discovered local terminal profiles before re-probing.
const PROFILE_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Eq)]
struct SettingsFileSignature {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

#[derive(Clone)]
struct CachedCatalogEntry {
    catalog: LocalProfileCatalog,
    captured_at: Instant,
    settings_sig: Option<SettingsFileSignature>,
}

#[derive(Default)]
struct ProfileCacheState {
    fast: Option<CachedCatalogEntry>,
    full: Option<CachedCatalogEntry>,
}

fn profile_cache() -> &'static RwLock<ProfileCacheState> {
    static CACHE: OnceLock<RwLock<ProfileCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(ProfileCacheState::default()))
}

fn current_settings_signature() -> Option<SettingsFileSignature> {
    let path = find_windows_terminal_settings_path()?;
    let meta = std::fs::metadata(&path).ok()?;
    Some(SettingsFileSignature {
        path,
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

fn is_cache_entry_fresh(
    entry: &CachedCatalogEntry,
    now: Instant,
    current_sig: Option<&SettingsFileSignature>,
) -> bool {
    now.saturating_duration_since(entry.captured_at) < PROFILE_CACHE_TTL
        && entry.settings_sig.as_ref() == current_sig
}

/// Semantic category of a discovered local terminal profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalProfileKind {
    PowerShell,
    CommandPrompt,
    Wsl,
    VisualStudio,
    Conda,
    GitBash,
    UnixShell,
    Custom,
}

impl LocalProfileKind {
    /// Short human-readable label suitable for secondary subtitles or badges.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PowerShell => "PowerShell",
            Self::CommandPrompt => "CMD",
            Self::Wsl => "WSL",
            Self::VisualStudio => "Visual Studio",
            Self::Conda => "Conda",
            Self::GitBash => "Git Bash",
            Self::UnixShell => "Shell",
            Self::Custom => "Custom",
        }
    }

    /// Canonical embedded SVG asset path for this local shell kind.
    pub const fn icon_asset_path(self) -> &'static str {
        match self {
            Self::PowerShell => "icons/square-terminal.svg",
            Self::Wsl => "icons/cpu.svg",
            Self::VisualStudio => "icons/code.svg",
            Self::Conda => "icons/package.svg",
            Self::GitBash => "icons/git-branch.svg",
            Self::CommandPrompt | Self::UnixShell | Self::Custom => "icons/terminal.svg",
        }
    }
}

/// Origin of a discovered [`LocalTerminalProfile`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalProfileSource {
    WindowsTerminal,
    WindowsTerminalFragment,
    SystemDetected,
}

/// A launchable local terminal profile discovered from Windows Terminal or the host OS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTerminalProfile {
    pub id: String,
    pub name: String,
    pub tab_title: Option<String>,
    pub shell: LocalShellConfig,
    pub icon_hint: Option<String>,
    pub kind: LocalProfileKind,
    pub source: LocalProfileSource,
    pub wt_source: Option<String>,
    pub is_default: bool,
    /// Optional per-profile terminal appearance overrides (theme, font, cursor, opacity, background image).
    pub appearance: Option<AppearanceOverrides>,
}

impl LocalTerminalProfile {
    /// Converts this profile into a local [`SessionTarget`] whose payload roundtrips
    /// identically through [`SessionTarget::as_local_config`].
    pub fn to_session_target(&self) -> SessionTarget {
        let mut target = SessionTarget::local(&self.shell);
        let label = self
            .tab_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.name);
        target.label = label.to_string();
        let subtitle = self
            .shell
            .program
            .as_deref()
            .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
            .filter(|s| !s.is_empty())
            .map_or_else(
                || self.kind.label().to_string(),
                |exe| format!("{} · {exe}", self.kind.label()),
            );
        target.subtitle = Some(subtitle);
        target.icon_path = Some(self.kind.icon_asset_path().to_string());
        target.set_profile_id(Some(&self.id));
        target.set_appearance_overrides(self.appearance.as_ref());
        target
    }
}

/// Snapshot of discovered local terminal profiles and optional Windows Terminal settings path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalProfileCatalog {
    pub profiles: Vec<LocalTerminalProfile>,
    pub settings_path: Option<PathBuf>,
}

impl LocalProfileCatalog {
    /// Returns the effective default profile ID honoring `preferred_profile_id` first,
    /// then the catalog's own `is_default` marker, then the first profile if present.
    pub fn effective_default_id(&self, preferred_profile_id: Option<&str>) -> Option<&str> {
        if let Some(pref) = preferred_profile_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(found) = self
                .profiles
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(pref) || p.name.eq_ignore_ascii_case(pref))
        {
            return Some(found.id.as_str());
        }
        self.profiles
            .iter()
            .find(|p| p.is_default)
            .or_else(|| self.profiles.first())
            .map(|p| p.id.as_str())
    }

    /// Resolves the default [`SessionTarget`] for new local tabs.
    pub fn resolve_default(
        &self,
        preferred_profile_id: Option<&str>,
        fallback_shell: Option<&str>,
    ) -> SessionTarget {
        if let Some(id) = self.effective_default_id(preferred_profile_id)
            && let Some(profile) = self.profiles.iter().find(|p| p.id == id)
        {
            return profile.to_session_target();
        }
        if let Some(shell) = fallback_shell.map(str::trim).filter(|s| !s.is_empty()) {
            return SessionTarget::local(&LocalShellConfig {
                program: Some(shell.to_string()),
                ..LocalShellConfig::default()
            });
        }
        SessionTarget::local_default()
    }

    /// Returns `true` if any profile came from Windows Terminal settings or fragments.
    pub fn has_windows_terminal_profiles(&self) -> bool {
        self.profiles.iter().any(|p| {
            matches!(
                p.source,
                LocalProfileSource::WindowsTerminal | LocalProfileSource::WindowsTerminalFragment
            )
        })
    }
}

/// Nested `catalog` metadata reported by `vswhere.exe`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct VisualStudioCatalog {
    #[serde(rename = "productLineVersion", default)]
    pub product_line_version: String,
}

/// Visual Studio installation metadata reported by `vswhere.exe`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct VisualStudioInstance {
    #[serde(rename = "instanceId", default)]
    pub instance_id: String,
    #[serde(rename = "installationPath", default)]
    pub installation_path: String,
    #[serde(rename = "installationVersion", default)]
    pub installation_version: String,
    #[serde(rename = "productLineVersion", default)]
    pub product_line_version: String,
    #[serde(default)]
    pub catalog: VisualStudioCatalog,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
}

impl VisualStudioInstance {
    /// Returns the `productLineVersion` from either the top-level object or nested `catalog`.
    pub fn effective_product_line_version(&self) -> &str {
        let top = self.product_line_version.trim();
        if top.is_empty() {
            self.catalog.product_line_version.trim()
        } else {
            top
        }
    }

    fn version_label(&self) -> String {
        let plv = self.effective_product_line_version();
        if !plv.is_empty() {
            plv.to_string()
        } else if let Some(major) = self.installation_version.split('.').next()
            && !major.trim().is_empty()
        {
            major.trim().to_string()
        } else if !self.display_name.trim().is_empty() {
            self.display_name.trim().to_string()
        } else {
            self.instance_id.clone()
        }
    }
}

/// Host environment snapshot passed into the pure Windows Terminal parser and fallback detector.
#[derive(Clone, Debug, Default)]
pub struct WindowsDiscoveryContext {
    pub env_vars: HashMap<String, String>,
    pub wsl_distros: Vec<String>,
    pub vs_instances: Vec<VisualStudioInstance>,
    pub pwsh_path: Option<PathBuf>,
    pub git_bash_path: Option<PathBuf>,
    pub fragment_files: Vec<(String, String)>,
}

impl WindowsDiscoveryContext {
    /// Looks up a Windows environment variable case-insensitively.
    pub fn get_env(&self, name: &str) -> Option<String> {
        if let Some(v) = self.env_vars.get(name) {
            return Some(v.clone());
        }
        self.env_vars
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn cmd_exe(&self) -> String {
        self.get_env("COMSPEC")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.get_env("SystemRoot")
                    .or_else(|| self.get_env("WINDIR"))
                    .map(|r| format!("{r}\\System32\\cmd.exe"))
            })
            .unwrap_or_else(|| r"C:\WINDOWS\System32\cmd.exe".to_string())
    }

    fn windows_powershell_exe(&self) -> String {
        self.get_env("SystemRoot")
            .or_else(|| self.get_env("WINDIR"))
            .map_or_else(
                || r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe".to_string(),
                |r| format!("{r}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"),
            )
    }

    /// Probes live Windows environment variables, fragment files, installed shells, and
    /// (when `include_subprocesses` is `true` on Windows) `vswhere.exe` and `wsl.exe`.
    pub fn probe_live(include_subprocesses: bool) -> Self {
        let mut env_vars = HashMap::new();
        for (k, v) in std::env::vars() {
            env_vars.insert(k, v);
        }

        #[cfg(target_os = "windows")]
        {
            let mut ctx = Self {
                env_vars,
                wsl_distros: Vec::new(),
                vs_instances: Vec::new(),
                pwsh_path: None,
                git_bash_path: None,
                fragment_files: Vec::new(),
            };
            ctx.pwsh_path = find_pwsh_windows(&ctx);
            ctx.git_bash_path = find_git_bash_windows(&ctx);
            ctx.fragment_files = read_windows_terminal_fragments(&ctx);
            if include_subprocesses {
                ctx.vs_instances = probe_vs_instances_windows(&ctx);
                ctx.wsl_distros = probe_wsl_distros_windows();
            }
            ctx
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = include_subprocesses;
            Self {
                env_vars,
                wsl_distros: Vec::new(),
                vs_instances: Vec::new(),
                pwsh_path: None,
                git_bash_path: None,
                fragment_files: Vec::new(),
            }
        }
    }
}

/// Strips a UTF-8 BOM, `//` line comments, `/* ... */` block comments, and trailing commas
/// before `]` or `}` while preserving string literals verbatim (including `https://...` URLs).
pub fn strip_jsonc(input: &str) -> String {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_string = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                let ch_start = i;
                i += 1;
                let ch = input[i..].chars().next().unwrap_or('\0');
                i += ch.len_utf8();
                out.push_str(&input[ch_start..i]);
                continue;
            }
            if b == b'"' {
                in_string = false;
                out.push('"');
                i += 1;
                continue;
            }
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    if bytes[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    strip_trailing_commas(&out)
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_string = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                let start = i;
                i += 1;
                let ch = input[i..].chars().next().unwrap_or('\0');
                i += ch.len_utf8();
                out.push_str(&input[start..i]);
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }

        if b == b',' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && (bytes[j] == b']' || bytes[j] == b'}') {
                i += 1;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Expands `%VAR%` placeholders using `lookup` (leaving unmatched `%` or unknown variables intact).
pub fn expand_windows_env_vars<F: Fn(&str) -> Option<String>>(input: &str, lookup: F) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('%') else {
            out.push('%');
            out.push_str(after_start);
            return out;
        };

        let var_name = &after_start[..end];
        if var_name.is_empty() {
            out.push_str("%%");
            rest = &after_start[end + 1..];
            continue;
        }

        if var_name.chars().any(char::is_whitespace) {
            out.push('%');
            out.push_str(var_name);
            // Keep trailing `%` in `rest` so sequences like `%100 %PATH%` still resolve `%PATH%`.
            rest = &after_start[end..];
        } else if let Some(val) = lookup(var_name) {
            out.push_str(&val);
            rest = &after_start[end + 1..];
        } else {
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            // Advance past the closing `%` so adjacent tokens like `%UNKNOWN%%PATH%` resolve `%PATH%`.
            rest = &after_start[end + 1..];
        }
    }

    out.push_str(rest);
    out
}

/// Splits a Windows Terminal `commandline` into `(program, args)` tuned for `portable-pty`'s
/// `CommandBuilder::append_quoted`:
/// - For PowerShell (`powershell.exe` / `pwsh.exe`), captures everything after `-Command` / `-c`
///   as a single argument (unwrapping a single balanced outer `"..."` pair if present).
/// - For `cmd.exe`, inserts `"call"` after `/K` or `/C` when the command payload has spaces in
///   its target batch/executable path to avoid `cmd.exe`'s outer-quote-stripping pitfall.
pub fn split_windows_commandline(cmdline: &str) -> Option<(String, Vec<String>)> {
    let trimmed = cmdline.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (program, mut remainder) = split_first_windows_token(trimmed)?;
    let exe_base = windows_basename(&program).to_ascii_lowercase();
    let is_powershell = matches!(
        exe_base.as_str(),
        "powershell.exe" | "powershell" | "pwsh.exe" | "pwsh"
    );
    let is_cmd = matches!(exe_base.as_str(), "cmd.exe" | "cmd");

    let mut args = Vec::new();
    while !remainder.trim_start().is_empty() {
        remainder = remainder.trim_start();
        let (tok, next_rest) = split_first_windows_token(remainder)?;
        let tok_lower = tok.to_ascii_lowercase();

        if is_powershell && (tok_lower == "-command" || tok_lower == "-c") {
            args.push(tok);
            let cmd_body = next_rest.trim();
            if !cmd_body.is_empty() {
                args.push(unwrap_single_outer_double_quotes(cmd_body).to_string());
            }
            return Some((program, args));
        }

        args.push(tok);
        remainder = next_rest;

        if is_cmd && (tok_lower == "/k" || tok_lower == "/c") {
            let tail = parse_windows_argv_tokens(remainder);
            if !tail.is_empty() {
                let first_lower = tail[0].to_ascii_lowercase();
                let first_has_ws = tail[0].chars().any(char::is_whitespace);
                let is_batch = Path::new(&first_lower).extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("cmd")
                });
                let needs_call =
                    first_lower != "call" && first_has_ws && (tail.len() >= 2 || is_batch);
                if needs_call {
                    args.push("call".to_string());
                }
                args.extend(tail);
            }
            return Some((program, args));
        }
    }

    Some((program, args))
}

fn split_first_windows_token(input: &str) -> Option<(String, &str)> {
    let s = input.trim_start();
    if s.is_empty() {
        return None;
    }

    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_quotes = false;
    let mut token = String::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            let mut backslashes = 0usize;
            while i < bytes.len() && bytes[i] == b'\\' {
                backslashes += 1;
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'"' {
                for _ in 0..(backslashes / 2) {
                    token.push('\\');
                }
                if backslashes.is_multiple_of(2) {
                    in_quotes = !in_quotes;
                } else {
                    token.push('"');
                }
                i += 1;
            } else {
                for _ in 0..backslashes {
                    token.push('\\');
                }
            }
            continue;
        }

        if b == b'"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }

        if !in_quotes && b.is_ascii_whitespace() {
            break;
        }

        let ch = s[i..].chars().next().unwrap_or('\0');
        token.push(ch);
        i += ch.len_utf8();
    }

    Some((token, &s[i..]))
}

fn parse_windows_argv_tokens(mut input: &str) -> Vec<String> {
    let mut out = Vec::new();
    while !input.trim_start().is_empty() {
        let Some((tok, rest)) = split_first_windows_token(input) else {
            break;
        };
        out.push(tok);
        input = rest;
    }
    out
}

fn unwrap_single_outer_double_quotes(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        // Only unwrap when the outer quotes form a single balanced pair with no unescaped interior quotes.
        let mut prev_bs = false;
        for ch in inner.chars() {
            if ch == '"' && !prev_bs {
                return s;
            }
            prev_bs = ch == '\\' && !prev_bs;
        }
        return inner;
    }
    s
}

fn windows_basename(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawWtSettings {
    #[serde(rename = "defaultProfile")]
    default_profile: Option<String>,
    #[serde(rename = "disabledProfileSources", default)]
    disabled_profile_sources: Vec<String>,
    profiles: Option<RawWtProfilesField>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RawWtProfilesField {
    List(Vec<RawWtProfile>),
    Object {
        #[serde(default)]
        defaults: RawWtProfile,
        #[serde(default)]
        list: Vec<RawWtProfile>,
    },
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawWtFragment {
    #[serde(default)]
    profiles: Vec<RawWtProfile>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawWtProfile {
    guid: Option<String>,
    updates: Option<String>,
    name: Option<String>,
    #[serde(rename = "tabTitle")]
    tab_title: Option<String>,
    commandline: Option<String>,
    #[serde(rename = "startingDirectory")]
    starting_directory: Option<String>,
    icon: Option<String>,
    hidden: Option<bool>,
    source: Option<String>,
}

fn normalize_guid(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .to_ascii_lowercase()
}

fn merge_profile_fields(base: &RawWtProfile, overlay: &RawWtProfile) -> RawWtProfile {
    RawWtProfile {
        guid: overlay.guid.clone().or_else(|| base.guid.clone()),
        updates: None,
        name: overlay.name.clone().or_else(|| base.name.clone()),
        tab_title: overlay.tab_title.clone().or_else(|| base.tab_title.clone()),
        commandline: overlay
            .commandline
            .clone()
            .or_else(|| base.commandline.clone()),
        starting_directory: overlay
            .starting_directory
            .clone()
            .or_else(|| base.starting_directory.clone()),
        icon: overlay.icon.clone().or_else(|| base.icon.clone()),
        hidden: overlay.hidden.or(base.hidden),
        source: overlay.source.clone().or_else(|| base.source.clone()),
    }
}

/// Parses Windows Terminal `settings.json` (JSONC) plus any fragment JSON files into
/// deduplicated, launchable [`LocalTerminalProfile`] entries.
pub fn parse_windows_terminal_settings(
    jsonc: &str,
    ctx: &WindowsDiscoveryContext,
) -> Vec<LocalTerminalProfile> {
    let cleaned = strip_jsonc(jsonc);
    let Ok(settings) = serde_json::from_str::<RawWtSettings>(&cleaned) else {
        tracing::warn!("failed to parse Windows Terminal settings.json");
        return Vec::new();
    };

    let (defaults, mut list) = match settings.profiles {
        Some(RawWtProfilesField::Object { defaults, list }) => (defaults, list),
        Some(RawWtProfilesField::List(list)) => (RawWtProfile::default(), list),
        None => (RawWtProfile::default(), Vec::new()),
    };

    // Apply Windows Terminal fragments (`updates` enrich matching entries; standalone entries append).
    let mut frag_updates: HashMap<String, RawWtProfile> = HashMap::new();
    let mut frag_standalone: Vec<(String, RawWtProfile)> = Vec::new();

    for (frag_source, frag_jsonc) in &ctx.fragment_files {
        let frag_clean = strip_jsonc(frag_jsonc);
        let Ok(frag) = serde_json::from_str::<RawWtFragment>(&frag_clean) else {
            continue;
        };
        for mut entry in frag.profiles {
            if let Some(target_guid) = entry.updates.as_deref() {
                let norm = normalize_guid(target_guid);
                frag_updates
                    .entry(norm)
                    .and_modify(|existing| *existing = merge_profile_fields(existing, &entry))
                    .or_insert(entry);
            } else {
                if entry.source.is_none() {
                    entry.source = Some(frag_source.clone());
                }
                frag_standalone.push((frag_source.clone(), entry));
            }
        }
    }

    let mut seen_guids: HashSet<String> = HashSet::new();
    for entry in &mut list {
        if let Some(guid) = entry.guid.as_deref() {
            let norm = normalize_guid(guid);
            seen_guids.insert(norm.clone());
            if let Some(frag_patch) = frag_updates.get(&norm) {
                // User settings.json overrides fragment defaults.
                *entry = merge_profile_fields(frag_patch, entry);
            }
        }
    }

    let mut is_from_fragment: Vec<bool> = vec![false; list.len()];
    for (_, frag_entry) in frag_standalone {
        if let Some(guid) = frag_entry.guid.as_deref()
            && !seen_guids.insert(normalize_guid(guid))
        {
            continue;
        }
        list.push(frag_entry);
        is_from_fragment.push(true);
    }

    let disabled_sources: HashSet<String> = settings
        .disabled_profile_sources
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let default_ref = settings.default_profile.as_deref().map(str::trim);
    let default_norm = default_ref.map(normalize_guid);

    // Track hidden WSL distro names so hidden generic entries aren't re-emitted.
    let mut seen_wsl_distros: HashSet<String> = HashSet::new();
    let mut vs_slot_indices: HashMap<(String, bool), usize> = HashMap::new();
    let mut profiles: Vec<LocalTerminalProfile> = Vec::new();

    for (raw_entry, from_fragment) in list.into_iter().zip(is_from_fragment) {
        let merged = merge_profile_fields(&defaults, &raw_entry);
        let name = merged
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Terminal")
            .to_string();

        let id = merged
            .guid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || format!("wt:{}", name.to_ascii_lowercase()),
                ToString::to_string,
            );

        let is_default = default_norm.as_deref().is_some_and(|dn| {
            normalize_guid(&id) == dn || default_ref.is_some_and(|dr| name.eq_ignore_ascii_case(dr))
        });

        let wt_source = merged
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        if merged.hidden == Some(true) {
            if is_wsl_profile(&name, wt_source.as_deref(), ctx) {
                seen_wsl_distros.insert(name.to_ascii_lowercase());
            }
            continue;
        }

        if let Some(ref src) = wt_source
            && disabled_sources.contains(&src.to_ascii_lowercase())
        {
            continue;
        }

        let explicit_cwd = merged
            .starting_directory
            .as_deref()
            .map(|d| expand_windows_env_vars(d, |var| ctx.get_env(var)))
            .and_then(|s| str_to_nonempty_pathbuf(&s));

        let icon_hint = merged
            .icon
            .as_deref()
            .map(|ic| expand_windows_env_vars(ic, |var| ctx.get_env(var)))
            .filter(|s| !s.trim().is_empty());

        let tab_title = merged
            .tab_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let profile_source = if from_fragment {
            LocalProfileSource::WindowsTerminalFragment
        } else {
            LocalProfileSource::WindowsTerminal
        };

        // 1. Explicit `commandline` entry.
        if let Some(raw_cmd) = merged
            .commandline
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let expanded = expand_windows_env_vars(raw_cmd, |var| ctx.get_env(var));
            let Some((program, args)) = split_windows_commandline(&expanded) else {
                continue;
            };
            let kind = classify_profile_kind(&name, &program, &args, wt_source.as_deref());
            profiles.push(LocalTerminalProfile {
                id,
                name,
                tab_title,
                shell: LocalShellConfig {
                    program: Some(program),
                    args,
                    working_dir: explicit_cwd,
                    env: std::collections::BTreeMap::default(),
                },
                icon_hint,
                kind,
                source: profile_source,
                wt_source,
                is_default,
                appearance: None,
            });
            continue;
        }

        // 2. Dynamic `source` entry without `commandline`.
        let Some(ref src) = wt_source else {
            continue;
        };

        if src.eq_ignore_ascii_case("Windows.Terminal.VisualStudio") {
            let Some((instance, is_ps, shell_cfg)) =
                resolve_vs_source_profile(&name, explicit_cwd, ctx)
            else {
                continue;
            };
            let dedup_key = (instance.instance_id.to_ascii_lowercase(), is_ps);
            let candidate = LocalTerminalProfile {
                id,
                name,
                tab_title,
                shell: shell_cfg,
                icon_hint,
                kind: LocalProfileKind::VisualStudio,
                source: profile_source,
                wt_source,
                is_default,
                appearance: None,
            };
            if let Some(&existing_idx) = vs_slot_indices.get(&dedup_key) {
                if candidate.is_default && !profiles[existing_idx].is_default {
                    profiles[existing_idx] = candidate;
                }
                continue;
            }
            vs_slot_indices.insert(dedup_key, profiles.len());
            profiles.push(candidate);
            continue;
        }

        if src.eq_ignore_ascii_case("Windows.Terminal.PowershellCore") {
            let Some(pwsh) = ctx.pwsh_path.as_ref() else {
                continue;
            };
            profiles.push(LocalTerminalProfile {
                id,
                name,
                tab_title,
                shell: LocalShellConfig {
                    program: Some(pwsh.to_string_lossy().into_owned()),
                    args: Vec::new(),
                    working_dir: explicit_cwd,
                    env: std::collections::BTreeMap::default(),
                },
                icon_hint,
                kind: LocalProfileKind::PowerShell,
                source: profile_source,
                wt_source,
                is_default,
                appearance: None,
            });
            continue;
        }

        if is_wsl_profile(&name, Some(src), ctx) {
            let distro_key = name.to_ascii_lowercase();
            if !seen_wsl_distros.insert(distro_key) {
                continue;
            }
            let distro_arg = ctx
                .wsl_distros
                .iter()
                .find(|d| d.eq_ignore_ascii_case(&name))
                .cloned()
                .unwrap_or_else(|| name.clone());
            let args = if explicit_cwd.is_some() {
                vec!["-d".to_string(), distro_arg]
            } else {
                vec![
                    "-d".to_string(),
                    distro_arg,
                    "--cd".to_string(),
                    "~".to_string(),
                ]
            };
            profiles.push(LocalTerminalProfile {
                id,
                name,
                tab_title,
                shell: LocalShellConfig {
                    program: Some("wsl.exe".to_string()),
                    args,
                    working_dir: explicit_cwd,
                    env: std::collections::BTreeMap::default(),
                },
                icon_hint,
                kind: LocalProfileKind::Wsl,
                source: profile_source,
                wt_source,
                is_default,
                appearance: None,
            });
        }

        // Skip unlaunchable dynamic sources such as `Windows.Terminal.Azure`.
    }

    profiles
}

fn str_to_nonempty_pathbuf(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

fn is_wsl_profile(name: &str, wt_source: Option<&str>, ctx: &WindowsDiscoveryContext) -> bool {
    if let Some(src) = wt_source {
        let lower = src.to_ascii_lowercase();
        if lower == "windows.terminal.wsl"
            || lower.starts_with("canonicalgrouplimited.")
            || lower.starts_with("thedebianproject.")
            || lower.starts_with("kalilinux.")
            || lower.starts_with("opensuse.")
        {
            return true;
        }
    }
    ctx.wsl_distros.iter().any(|d| d.eq_ignore_ascii_case(name))
}

fn resolve_vs_source_profile(
    profile_name: &str,
    explicit_cwd: Option<PathBuf>,
    ctx: &WindowsDiscoveryContext,
) -> Option<(VisualStudioInstance, bool, LocalShellConfig)> {
    if ctx.vs_instances.is_empty() {
        return None;
    }

    let name_lower = profile_name.to_ascii_lowercase();
    let is_ps = name_lower.contains("powershell");

    let instance = ctx
        .vs_instances
        .iter()
        .find(|inst| {
            let ver = inst.version_label().to_ascii_lowercase();
            let plv = inst.effective_product_line_version().to_ascii_lowercase();
            let disp = inst.display_name.to_ascii_lowercase();
            (!ver.is_empty() && name_lower.contains(&ver))
                || (!plv.is_empty() && name_lower.contains(&plv))
                || (!disp.is_empty() && name_lower.contains(&disp))
        })
        .or_else(|| ctx.vs_instances.first())?
        .clone();

    let install_path = instance.installation_path.trim_end_matches(['\\', '/']);
    if install_path.is_empty() {
        return None;
    }

    if is_ps {
        let dll = format!(r"{install_path}\Common7\Tools\Microsoft.VisualStudio.DevShell.dll");
        let cmd = format!(
            "& {{ Import-Module '{dll}'; Enter-VsDevShell {} -SkipAutomaticLocation }}",
            instance.instance_id
        );
        Some((
            instance,
            true,
            LocalShellConfig {
                program: Some(ctx.windows_powershell_exe()),
                args: vec!["-NoExit".to_string(), "-Command".to_string(), cmd],
                working_dir: explicit_cwd,
                env: std::collections::BTreeMap::default(),
            },
        ))
    } else {
        let bat = format!(r"{install_path}\Common7\Tools\VsDevCmd.bat");
        let launch_bat = format!(r"{install_path}\Common7\Tools\LaunchDevCmd.bat");
        let script = if Path::new(&bat).is_file() || !Path::new(&launch_bat).is_file() {
            bat
        } else {
            launch_bat
        };
        Some((
            instance,
            false,
            LocalShellConfig {
                program: Some(ctx.cmd_exe()),
                args: vec!["/k".to_string(), "call".to_string(), script],
                working_dir: explicit_cwd,
                env: std::collections::BTreeMap::default(),
            },
        ))
    }
}

fn classify_profile_kind(
    name: &str,
    program: &str,
    args: &[String],
    wt_source: Option<&str>,
) -> LocalProfileKind {
    let name_lower = name.to_ascii_lowercase();
    let exe_lower = windows_basename(program).to_ascii_lowercase();
    let args_joined = args.join(" ").to_ascii_lowercase();

    if name_lower.contains("conda") || args_joined.contains("conda") {
        return LocalProfileKind::Conda;
    }
    if wt_source.is_some_and(|s| s.eq_ignore_ascii_case("Windows.Terminal.VisualStudio"))
        || name_lower.contains("developer command prompt")
        || name_lower.contains("developer powershell")
    {
        return LocalProfileKind::VisualStudio;
    }
    if exe_lower == "wsl.exe" || exe_lower == "wsl" {
        return LocalProfileKind::Wsl;
    }
    if name_lower.contains("git bash")
        || (exe_lower == "bash.exe" && program.to_ascii_lowercase().contains("git"))
    {
        return LocalProfileKind::GitBash;
    }
    if matches!(
        exe_lower.as_str(),
        "pwsh.exe" | "pwsh" | "powershell.exe" | "powershell"
    ) {
        return LocalProfileKind::PowerShell;
    }
    if matches!(exe_lower.as_str(), "cmd.exe" | "cmd") {
        return LocalProfileKind::CommandPrompt;
    }
    LocalProfileKind::Custom
}

/// Detects common Windows shells when Windows Terminal `settings.json` is absent or empty.
pub fn detect_windows_fallback_profiles(
    ctx: &WindowsDiscoveryContext,
) -> Vec<LocalTerminalProfile> {
    let mut profiles = Vec::new();

    if let Some(ref pwsh) = ctx.pwsh_path {
        profiles.push(LocalTerminalProfile {
            id: "sys:pwsh".to_string(),
            name: "PowerShell".to_string(),
            tab_title: None,
            shell: LocalShellConfig {
                program: Some(pwsh.to_string_lossy().into_owned()),
                ..LocalShellConfig::default()
            },
            icon_hint: None,
            kind: LocalProfileKind::PowerShell,
            source: LocalProfileSource::SystemDetected,
            wt_source: None,
            is_default: true,
            appearance: None,
        });
    }

    profiles.push(LocalTerminalProfile {
        id: "sys:powershell".to_string(),
        name: "Windows PowerShell".to_string(),
        tab_title: None,
        shell: LocalShellConfig {
            program: Some(ctx.windows_powershell_exe()),
            ..LocalShellConfig::default()
        },
        icon_hint: None,
        kind: LocalProfileKind::PowerShell,
        source: LocalProfileSource::SystemDetected,
        wt_source: None,
        is_default: profiles.is_empty(),
        appearance: None,
    });

    profiles.push(LocalTerminalProfile {
        id: "sys:cmd".to_string(),
        name: "Command Prompt".to_string(),
        tab_title: None,
        shell: LocalShellConfig {
            program: Some(ctx.cmd_exe()),
            ..LocalShellConfig::default()
        },
        icon_hint: None,
        kind: LocalProfileKind::CommandPrompt,
        source: LocalProfileSource::SystemDetected,
        wt_source: None,
        is_default: false,
        appearance: None,
    });

    if let Some(ref git_bash) = ctx.git_bash_path {
        profiles.push(LocalTerminalProfile {
            id: "sys:git-bash".to_string(),
            name: "Git Bash".to_string(),
            tab_title: None,
            shell: LocalShellConfig {
                program: Some(git_bash.to_string_lossy().into_owned()),
                args: vec!["--login".to_string(), "-i".to_string()],
                ..LocalShellConfig::default()
            },
            icon_hint: None,
            kind: LocalProfileKind::GitBash,
            source: LocalProfileSource::SystemDetected,
            wt_source: None,
            is_default: false,
            appearance: None,
        });
    }

    for inst in &ctx.vs_instances {
        let ver = inst.version_label();
        let install_path = inst.installation_path.trim_end_matches(['\\', '/']);
        if install_path.is_empty() {
            continue;
        }
        let dev_cmd_name = format!("Developer Command Prompt for VS {ver}");
        if let Some((_, _, shell)) = resolve_vs_source_profile(&dev_cmd_name, None, ctx) {
            profiles.push(LocalTerminalProfile {
                id: format!("sys:vs-cmd:{}", inst.instance_id),
                name: dev_cmd_name,
                tab_title: None,
                shell,
                icon_hint: None,
                kind: LocalProfileKind::VisualStudio,
                source: LocalProfileSource::SystemDetected,
                wt_source: None,
                is_default: false,
                appearance: None,
            });
        }
        let dev_ps_name = format!("Developer PowerShell for VS {ver}");
        if let Some((_, _, shell)) = resolve_vs_source_profile(&dev_ps_name, None, ctx) {
            profiles.push(LocalTerminalProfile {
                id: format!("sys:vs-ps:{}", inst.instance_id),
                name: dev_ps_name,
                tab_title: None,
                shell,
                icon_hint: None,
                kind: LocalProfileKind::VisualStudio,
                source: LocalProfileSource::SystemDetected,
                wt_source: None,
                is_default: false,
                appearance: None,
            });
        }
    }

    for distro in &ctx.wsl_distros {
        let lower = distro.to_ascii_lowercase();
        if lower == "docker-desktop" || lower == "docker-desktop-data" {
            continue;
        }
        profiles.push(LocalTerminalProfile {
            id: format!("sys:wsl:{lower}"),
            name: distro.clone(),
            tab_title: None,
            shell: LocalShellConfig {
                program: Some("wsl.exe".to_string()),
                args: vec![
                    "-d".to_string(),
                    distro.clone(),
                    "--cd".to_string(),
                    "~".to_string(),
                ],
                ..LocalShellConfig::default()
            },
            icon_hint: None,
            kind: LocalProfileKind::Wsl,
            source: LocalProfileSource::SystemDetected,
            wt_source: None,
            is_default: false,
            appearance: None,
        });
    }

    profiles
}

/// Returns the first existing Windows Terminal `settings.json` path (Stable, Preview, or Unpackaged).
pub fn find_windows_terminal_settings_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir)?;
        let candidates = [
            local_app_data
                .join("Packages")
                .join("Microsoft.WindowsTerminal_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json"),
            local_app_data
                .join("Packages")
                .join("Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe")
                .join("LocalState")
                .join("settings.json"),
            local_app_data
                .join("Microsoft")
                .join("Windows Terminal")
                .join("settings.json"),
        ];
        candidates.into_iter().find(|p| p.is_file())
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Fast local profile discovery (<1ms): reads Windows Terminal `settings.json` + fragments
/// without spawning external subprocesses (`vswhere.exe` / `wsl.exe`).
///
/// Backed by a process-wide cache (30s TTL + Windows Terminal `settings.json` mtime/len check)
/// so opening additional windows or restoring tabs avoids repeated `PATH` stat scans and file I/O.
/// Automatically upgrades to the cached full catalog once full discovery has completed.
pub fn discover_local_profiles_fast() -> LocalProfileCatalog {
    let now = Instant::now();
    let current_sig = current_settings_signature();
    {
        let guard = profile_cache().read();
        if let Some(ref full) = guard.full
            && is_cache_entry_fresh(full, now, current_sig.as_ref())
        {
            return full.catalog.clone();
        }
        if let Some(ref fast) = guard.fast
            && is_cache_entry_fresh(fast, now, current_sig.as_ref())
        {
            return fast.catalog.clone();
        }
    }

    let catalog = discover_local_profiles_impl(false);
    let mut guard = profile_cache().write();
    guard.fast = Some(CachedCatalogEntry {
        catalog: catalog.clone(),
        captured_at: Instant::now(),
        settings_sig: current_sig,
    });
    catalog
}

/// Full local profile discovery including `vswhere.exe` and `wsl.exe` probes on Windows.
///
/// Backed by a process-wide cache (30s TTL + Windows Terminal `settings.json` mtime/len check).
/// Use [`refresh_local_profiles`] to bypass the cache on explicit user refresh.
pub fn discover_local_profiles() -> LocalProfileCatalog {
    let now = Instant::now();
    let current_sig = current_settings_signature();
    {
        let guard = profile_cache().read();
        if let Some(ref full) = guard.full
            && is_cache_entry_fresh(full, now, current_sig.as_ref())
        {
            return full.catalog.clone();
        }
    }

    let catalog = discover_local_profiles_impl(true);
    let mut guard = profile_cache().write();
    guard.full = Some(CachedCatalogEntry {
        catalog: catalog.clone(),
        captured_at: Instant::now(),
        settings_sig: current_sig,
    });
    catalog
}

/// Forces a fresh full local profile discovery (bypassing and refreshing the process-wide cache).
pub fn refresh_local_profiles() -> LocalProfileCatalog {
    let current_sig = current_settings_signature();
    let catalog = discover_local_profiles_impl(true);
    let mut guard = profile_cache().write();
    guard.full = Some(CachedCatalogEntry {
        catalog: catalog.clone(),
        captured_at: Instant::now(),
        settings_sig: current_sig,
    });
    guard.fast = None;
    catalog
}

/// Clears the process-wide discovered local profile cache so the next lookup re-probes disk/OS.
pub fn invalidate_local_profiles_cache() {
    let mut guard = profile_cache().write();
    guard.fast = None;
    guard.full = None;
}

/// Returns the currently cached [`LocalProfileCatalog`] (preferring full over fast) without
/// performing any filesystem I/O or subprocess probes, or `None` if the cache is cold.
pub fn cached_local_profiles() -> Option<LocalProfileCatalog> {
    let guard = profile_cache().read();
    guard
        .full
        .as_ref()
        .or(guard.fast.as_ref())
        .map(|entry| entry.catalog.clone())
}

/// Non-blocking async wrapper running full [`discover_local_profiles`] on Tokio's blocking pool
/// so UI/async threads never stall on `vswhere.exe` or `wsl.exe`.
pub async fn discover_local_profiles_async() -> LocalProfileCatalog {
    tokio::task::spawn_blocking(discover_local_profiles)
        .await
        .unwrap_or_default()
}

/// Non-blocking async wrapper running [`discover_local_profiles_fast`] on Tokio's blocking pool.
pub async fn discover_local_profiles_fast_async() -> LocalProfileCatalog {
    tokio::task::spawn_blocking(discover_local_profiles_fast)
        .await
        .unwrap_or_default()
}

/// Non-blocking async wrapper running [`refresh_local_profiles`] on Tokio's blocking pool.
pub async fn refresh_local_profiles_async() -> LocalProfileCatalog {
    tokio::task::spawn_blocking(refresh_local_profiles)
        .await
        .unwrap_or_default()
}

fn discover_local_profiles_impl(include_subprocesses: bool) -> LocalProfileCatalog {
    #[cfg(target_os = "windows")]
    {
        let ctx = WindowsDiscoveryContext::probe_live(include_subprocesses);
        let settings_path = find_windows_terminal_settings_path();
        if let Some(ref path) = settings_path
            && let Ok(raw) = std::fs::read_to_string(path)
        {
            let parsed = parse_windows_terminal_settings(&raw, &ctx);
            if !parsed.is_empty() {
                return LocalProfileCatalog {
                    profiles: parsed,
                    settings_path,
                };
            }
        }
        LocalProfileCatalog {
            profiles: detect_windows_fallback_profiles(&ctx),
            settings_path,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = include_subprocesses;
        discover_unix_profiles()
    }
}

#[cfg(not(target_os = "windows"))]
fn discover_unix_profiles() -> LocalProfileCatalog {
    let mut profiles = Vec::new();
    let mut seen = HashSet::new();

    let env_shell = std::env::var("SHELL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && Path::new(s).is_file());

    if let Some(ref sh) = env_shell {
        seen.insert(sh.clone());
        let name = Path::new(sh)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(sh)
            .to_string();
        profiles.push(LocalTerminalProfile {
            id: format!("unix:{sh}"),
            name,
            tab_title: None,
            shell: LocalShellConfig {
                program: Some(sh.clone()),
                args: vec!["-l".to_string()],
                ..LocalShellConfig::default()
            },
            icon_hint: None,
            kind: LocalProfileKind::UnixShell,
            source: LocalProfileSource::SystemDetected,
            wt_source: None,
            is_default: true,
            appearance: None,
        });
    }

    if let Ok(etc_shells) = std::fs::read_to_string("/etc/shells") {
        for line in etc_shells.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || !Path::new(trimmed).is_file() {
                continue;
            }
            if !seen.insert(trimmed.to_string()) {
                continue;
            }
            let name = Path::new(trimmed)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(trimmed)
                .to_string();
            profiles.push(LocalTerminalProfile {
                id: format!("unix:{trimmed}"),
                name,
                tab_title: None,
                shell: LocalShellConfig {
                    program: Some(trimmed.to_string()),
                    args: vec!["-l".to_string()],
                    ..LocalShellConfig::default()
                },
                icon_hint: None,
                kind: LocalProfileKind::UnixShell,
                source: LocalProfileSource::SystemDetected,
                wt_source: None,
                is_default: profiles.is_empty(),
                appearance: None,
            });
        }
    }

    LocalProfileCatalog {
        profiles,
        settings_path: None,
    }
}

#[cfg(target_os = "windows")]
fn find_pwsh_windows(ctx: &WindowsDiscoveryContext) -> Option<PathBuf> {
    // Check the canonical PowerShell 7 installation path first (1 stat) before scanning
    // potentially dozens of `PATH` entries.
    if let Some(pf) = ctx.get_env("ProgramFiles") {
        let candidate = PathBuf::from(pf)
            .join("PowerShell")
            .join("7")
            .join("pwsh.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(path_var) = ctx.get_env("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("pwsh.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn find_git_bash_windows(ctx: &WindowsDiscoveryContext) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(pf) = ctx.get_env("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join("Git").join("bin").join("bash.exe"));
    }
    if let Some(pfx86) = ctx.get_env("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(&pfx86)
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    if let Some(local) = ctx.get_env("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(&local)
                .join("Programs")
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(target_os = "windows")]
fn read_windows_terminal_fragments(ctx: &WindowsDiscoveryContext) -> Vec<(String, String)> {
    let mut roots = Vec::new();
    if let Some(local) = ctx.get_env("LOCALAPPDATA") {
        roots.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("Windows Terminal")
                .join("Fragments"),
        );
    }
    if let Some(prog_data) = ctx.get_env("ProgramData") {
        roots.push(
            PathBuf::from(prog_data)
                .join("Microsoft")
                .join("Windows Terminal")
                .join("Fragments"),
        );
    }

    let mut out = Vec::new();
    for root in roots {
        let Ok(app_dirs) = std::fs::read_dir(&root) else {
            continue;
        };
        for app_entry in app_dirs.flatten() {
            let app_path = app_entry.path();
            if !app_path.is_dir() {
                continue;
            }
            let source_name = app_entry.file_name().to_string_lossy().into_owned();
            let Ok(files) = std::fs::read_dir(&app_path) else {
                continue;
            };
            for file in files.flatten() {
                let fp = file.path();
                if fp.is_file()
                    && fp
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                    && let Ok(contents) = std::fs::read_to_string(&fp)
                {
                    out.push((source_name.clone(), contents));
                }
            }
        }
    }
    out
}

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
fn probe_vs_instances_windows(ctx: &WindowsDiscoveryContext) -> Vec<VisualStudioInstance> {
    use std::os::windows::process::CommandExt;

    let Some(pfx86) = ctx
        .get_env("ProgramFiles(x86)")
        .or_else(|| ctx.get_env("ProgramFiles"))
    else {
        return Vec::new();
    };
    let vswhere = PathBuf::from(pfx86)
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    if !vswhere.is_file() {
        return Vec::new();
    }

    let Ok(output) = std::process::Command::new(vswhere)
        .args(["-all", "-prerelease", "-format", "json"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };

    if !output.status.success() {
        return Vec::new();
    }
    serde_json::from_slice::<Vec<VisualStudioInstance>>(&output.stdout).unwrap_or_default()
}

#[cfg(target_os = "windows")]
fn probe_wsl_distros_windows() -> Vec<String> {
    use std::os::windows::process::CommandExt;

    let Ok(output) = std::process::Command::new("wsl.exe")
        .args(["--list", "--quiet"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };

    if !output.status.success() || output.stdout.is_empty() {
        return Vec::new();
    }
    decode_wsl_output(&output.stdout)
}

#[cfg(any(target_os = "windows", test))]
fn decode_wsl_output(bytes: &[u8]) -> Vec<String> {
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else if bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes.contains(&0) {
        let u16s: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };

    text.lines()
        .map(|l| l.trim().trim_matches('\0').trim())
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_jsonc_handles_bom_comments_trailing_commas_and_preserves_urls() {
        let raw = "\u{feff}{\n\
            // line comment\n\
            \"$help\": \"https://aka.ms/terminal-documentation\",\n\
            /* block\n\
               comment */\n\
            \"list\": [\n\
                { \"name\": \"PS /* not comment */ // url\", },\n\
            ],\n\
        }";
        let cleaned = strip_jsonc(raw);
        let parsed: serde_json::Value = serde_json::from_str(&cleaned).expect("valid JSON");
        assert_eq!(parsed["$help"], "https://aka.ms/terminal-documentation");
        assert_eq!(parsed["list"][0]["name"], "PS /* not comment */ // url");
    }

    #[test]
    fn expand_windows_env_vars_is_case_insensitive_and_safe() {
        let vars: HashMap<&str, &str> = HashMap::from([
            ("SystemRoot", r"C:\WINDOWS"),
            ("USERPROFILE", r"C:\Users\dev"),
            ("PATH", r"C:\bin"),
        ]);
        let lookup = |k: &str| {
            vars.iter()
                .find(|(vk, _)| vk.eq_ignore_ascii_case(k))
                .map(|(_, v)| (*v).to_string())
        };

        assert_eq!(
            expand_windows_env_vars(r"%systemroot%\System32\cmd.exe", lookup),
            r"C:\WINDOWS\System32\cmd.exe"
        );
        assert_eq!(
            expand_windows_env_vars(r"%UNKNOWN%%PATH%", lookup),
            r"%UNKNOWN%C:\bin"
        );
        assert_eq!(
            expand_windows_env_vars(r"%100 %PATH%", lookup),
            r"%100 C:\bin"
        );
        assert_eq!(
            expand_windows_env_vars(r"trailing %", lookup),
            r"trailing %"
        );
    }

    #[test]
    fn split_windows_commandline_handles_powershell_conda_and_cmd_spaces() {
        // Simple PowerShell
        let (prog, args) =
            split_windows_commandline(r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe")
                .unwrap();
        assert_eq!(
            prog,
            r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe"
        );
        assert_eq!(args, [] as [String; 0]);

        // Anaconda PowerShell Prompt: keep everything after `-Command` as a single argument!
        let conda_ps = "\"C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -ExecutionPolicy ByPass -NoExit -Command & 'C:\\Users\\luoli\\miniconda3\\shell\\condabin\\conda-hook.ps1' ; conda activate 'C:\\Users\\luoli\\miniconda3' ";
        let (prog, args) = split_windows_commandline(conda_ps).unwrap();
        assert_eq!(
            prog,
            r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe"
        );
        assert_eq!(
            args,
            vec![
                "-ExecutionPolicy",
                "ByPass",
                "-NoExit",
                "-Command",
                "& 'C:\\Users\\luoli\\miniconda3\\shell\\condabin\\conda-hook.ps1' ; conda activate 'C:\\Users\\luoli\\miniconda3'"
            ]
        );

        // Quoted PowerShell `-Command "..."` unwraps single balanced pair
        let quoted_ps = r#"pwsh.exe -NoExit -Command "Write-Host 'hello'""#;
        let (_, args) = split_windows_commandline(quoted_ps).unwrap();
        assert_eq!(args, vec!["-NoExit", "-Command", "Write-Host 'hello'"]);

        // Anaconda CMD (no space in activate.bat path -> no extra `call`)
        let conda_cmd = r#""C:\WINDOWS\System32\cmd.exe" /K C:\Users\luoli\miniconda3\Scripts\activate.bat C:\Users\luoli\miniconda3"#;
        let (prog, args) = split_windows_commandline(conda_cmd).unwrap();
        assert_eq!(prog, r"C:\WINDOWS\System32\cmd.exe");
        assert_eq!(
            args,
            vec![
                "/K",
                r"C:\Users\luoli\miniconda3\Scripts\activate.bat",
                r"C:\Users\luoli\miniconda3"
            ]
        );

        // CMD /K with spaces in batch path -> inserts `call`
        let spaced_cmd = r#""C:\WINDOWS\System32\cmd.exe" /K "C:\Program Files\VS\VsDevCmd.bat""#;
        let (_, args) = split_windows_commandline(spaced_cmd).unwrap();
        assert_eq!(
            args,
            vec!["/K", "call", r"C:\Program Files\VS\VsDevCmd.bat"]
        );

        // Git Bash
        let (prog, args) =
            split_windows_commandline(r#""C:\Program Files\Git\bin\bash.exe" --login -i"#).unwrap();
        assert_eq!(prog, r"C:\Program Files\Git\bin\bash.exe");
        assert_eq!(args, vec!["--login", "-i"]);
    }

    #[test]
    fn parse_realistic_windows_terminal_settings_dedups_vs_and_wsl_and_applies_fragments() {
        let settings_jsonc = r#"{
            // Windows Terminal comment
            "$help": "https://aka.ms/terminal-documentation",
            "defaultProfile": "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}",
            "profiles": {
                "defaults": {
                    "startingDirectory": "%USERPROFILE%"
                },
                "list": [
                    {
                        "commandline": "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
                        "guid": "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}",
                        "hidden": false,
                        "name": "Windows PowerShell"
                    },
                    {
                        "commandline": "%SystemRoot%\\System32\\cmd.exe",
                        "guid": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}",
                        "hidden": false,
                        "name": "命令提示符"
                    },
                    {
                        "guid": "{b453ae62-4e3d-5e58-b989-0a998ec441b8}",
                        "hidden": false,
                        "name": "Azure Cloud Shell",
                        "source": "Windows.Terminal.Azure"
                    },
                    {
                        "guid": "{7ac71f12-0792-5f04-856c-58a971579e33}",
                        "hidden": false,
                        "name": "Developer Command Prompt for VS 18",
                        "source": "Windows.Terminal.VisualStudio"
                    },
                    {
                        "guid": "{34bf02bf-5bf7-5445-bf8d-3ace49ff8bdb}",
                        "hidden": false,
                        "name": "Developer PowerShell for VS 18",
                        "source": "Windows.Terminal.VisualStudio"
                    },
                    {
                        "guid": "{abc65238-5d69-5002-8f61-20fe669bd522}",
                        "hidden": false,
                        "name": "Developer Command Prompt for VS 18",
                        "source": "Windows.Terminal.VisualStudio"
                    },
                    {
                        "guid": "{db148bea-a826-5590-a8df-216b98bb6af8}",
                        "hidden": false,
                        "name": "Developer PowerShell for VS 18",
                        "source": "Windows.Terminal.VisualStudio"
                    },
                    {
                        "guid": "{51855cb2-8cce-5362-8f54-464b92b32386}",
                        "hidden": false,
                        "name": "Ubuntu",
                        "source": "CanonicalGroupLimited.Ubuntu_79rhkp1fndgsc"
                    },
                    {
                        "guid": "{2c4de342-38b7-51cf-b940-2309a097f518}",
                        "hidden": true,
                        "name": "Ubuntu",
                        "source": "Windows.Terminal.Wsl"
                    },
                    {
                        "commandline": "\"%WINDIR%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -ExecutionPolicy ByPass -NoExit -Command & 'C:\\Users\\luoli\\miniconda3\\shell\\condabin\\conda-hook.ps1' ; conda activate 'C:\\Users\\luoli\\miniconda3' ",
                        "guid": "{baef6041-a2f3-5472-b295-a7d7fb0ed62f}",
                        "name": "Anaconda PowerShell Prompt (miniconda3)",
                        "startingDirectory": "%USERPROFILE%"
                    },
                    {
                        "commandline": "\"%WINDIR%\\System32\\cmd.exe\" /K C:\\Users\\luoli\\miniconda3\\Scripts\\activate.bat C:\\Users\\luoli\\miniconda3",
                        "guid": "{35427e1d-45ad-517a-8692-8d5e4093f90f}",
                        "name": "Anaconda Prompt (miniconda3)",
                        "startingDirectory": "%USERPROFILE%"
                    },
                ]
            }
        }"#;

        let frag = r#"{
            "profiles": [
                {
                    "updates": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}",
                    "tabTitle": "CMD Fragment Title"
                },
                {
                    "guid": "{99999999-1111-2222-3333-444444444444}",
                    "name": "Custom Fragment Shell",
                    "commandline": "C:\\Tools\\custom.exe"
                }
            ]
        }"#;

        let mut env_vars = HashMap::new();
        env_vars.insert("SystemRoot".to_string(), r"C:\WINDOWS".to_string());
        env_vars.insert("WINDIR".to_string(), r"C:\WINDOWS".to_string());
        env_vars.insert(
            "COMSPEC".to_string(),
            r"C:\WINDOWS\System32\cmd.exe".to_string(),
        );
        env_vars.insert("USERPROFILE".to_string(), r"C:\Users\luoli".to_string());

        let ctx = WindowsDiscoveryContext {
            env_vars,
            wsl_distros: vec!["Ubuntu".to_string(), "docker-desktop".to_string()],
            vs_instances: vec![VisualStudioInstance {
                instance_id: "f2fe7749".to_string(),
                installation_path: r"C:\Program Files\Microsoft Visual Studio\18\Enterprise"
                    .to_string(),
                installation_version: "18.13.12511.8".to_string(),
                product_line_version: "18".to_string(),
                catalog: VisualStudioCatalog::default(),
                display_name: "Visual Studio Enterprise 2026".to_string(),
            }],
            pwsh_path: Some(PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe")),
            git_bash_path: Some(PathBuf::from(r"C:\Program Files\Git\bin\bash.exe")),
            fragment_files: vec![("Vendor.Fragment".to_string(), frag.to_string())],
        };

        let profiles = parse_windows_terminal_settings(settings_jsonc, &ctx);
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Windows PowerShell",
                "命令提示符",
                "Developer Command Prompt for VS 18",
                "Developer PowerShell for VS 18",
                "Ubuntu",
                "Anaconda PowerShell Prompt (miniconda3)",
                "Anaconda Prompt (miniconda3)",
                "Custom Fragment Shell",
            ]
        );

        assert!(profiles[0].is_default);
        assert_eq!(profiles[1].tab_title.as_deref(), Some("CMD Fragment Title"));
        assert_eq!(profiles[2].kind, LocalProfileKind::VisualStudio);
        assert_eq!(profiles[2].shell.args[0], "/k");
        assert_eq!(profiles[2].shell.args[1], "call");
        assert!(profiles[3].shell.args[2].contains("Enter-VsDevShell f2fe7749"));
        assert_eq!(profiles[4].kind, LocalProfileKind::Wsl);
        assert_eq!(profiles[4].shell.args, vec!["-d", "Ubuntu"]);
        assert_eq!(profiles[5].kind, LocalProfileKind::Conda);
        assert_eq!(profiles[6].kind, LocalProfileKind::Conda);
        assert_eq!(
            profiles[7].source,
            LocalProfileSource::WindowsTerminalFragment
        );

        // SessionTarget payload roundtrips cleanly into LocalShellConfig.
        let target = profiles[5].to_session_target();
        assert_eq!(target.as_local_config(), Some(profiles[5].shell.clone()));
        assert_eq!(target.profile_id(), Some(profiles[5].id.as_str()));
        assert_eq!(target.appearance_overrides(), None);

        // Attaching per-profile AppearanceOverrides embeds cleanly without breaking LocalShellConfig.
        let mut styled_profile = profiles[5].clone();
        styled_profile.appearance = Some(AppearanceOverrides {
            theme: Some("tokyo-night".to_string()),
            font_family: Some("Fira Code".to_string()),
            font_size: Some(15.0),
            cursor_shape: Some(pawsh_core::CursorShape::Beam),
            ..AppearanceOverrides::default()
        });
        let styled_target = styled_profile.to_session_target();
        assert_eq!(styled_target.as_local_config(), Some(styled_profile.shell));
        assert_eq!(
            styled_target.appearance_overrides(),
            styled_profile.appearance
        );
    }

    #[test]
    fn decode_wsl_output_handles_utf16le_and_utf8() {
        let utf16_bytes: Vec<u8> = "Ubuntu\r\ndocker-desktop\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(
            decode_wsl_output(&utf16_bytes),
            vec!["Ubuntu".to_string(), "docker-desktop".to_string()]
        );

        assert_eq!(
            decode_wsl_output(b"Debian\nAlpine\n"),
            vec!["Debian".to_string(), "Alpine".to_string()]
        );
    }

    #[test]
    fn fallback_detection_skips_docker_desktop_wsl_and_includes_vs() {
        let mut env_vars = HashMap::new();
        env_vars.insert("SystemRoot".to_string(), r"C:\WINDOWS".to_string());
        let ctx = WindowsDiscoveryContext {
            env_vars,
            wsl_distros: vec![
                "Ubuntu".to_string(),
                "docker-desktop".to_string(),
                "docker-desktop-data".to_string(),
            ],
            vs_instances: vec![VisualStudioInstance {
                instance_id: "abc123".to_string(),
                installation_path: r"C:\VS\18".to_string(),
                installation_version: "18.0".to_string(),
                product_line_version: "18".to_string(),
                catalog: VisualStudioCatalog::default(),
                display_name: "VS 2026".to_string(),
            }],
            pwsh_path: Some(PathBuf::from(r"C:\pwsh.exe")),
            git_bash_path: Some(PathBuf::from(r"C:\Git\bin\bash.exe")),
            fragment_files: Vec::new(),
        };

        let profiles = detect_windows_fallback_profiles(&ctx);
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"PowerShell"));
        assert!(names.contains(&"Windows PowerShell"));
        assert!(names.contains(&"Command Prompt"));
        assert!(names.contains(&"Git Bash"));
        assert!(names.contains(&"Developer Command Prompt for VS 18"));
        assert!(names.contains(&"Developer PowerShell for VS 18"));
        assert!(names.contains(&"Ubuntu"));
        assert!(!names.contains(&"docker-desktop"));
        assert!(!names.contains(&"docker-desktop-data"));
        assert!(profiles[0].is_default);
    }

    #[test]
    fn vswhere_nested_catalog_product_line_version_deserializes() {
        let json = r#"[
            {
                "instanceId": "f2fe7749",
                "installationPath": "C:\\Program Files\\Microsoft Visual Studio\\18\\Enterprise",
                "installationVersion": "18.13.12511.8",
                "displayName": "Visual Studio Enterprise 2026",
                "catalog": {
                    "productLineVersion": "18"
                }
            }
        ]"#;
        let parsed: Vec<VisualStudioInstance> =
            serde_json::from_str(json).expect("vswhere JSON parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].effective_product_line_version(), "18");
        assert_eq!(parsed[0].version_label(), "18");
    }

    #[tokio::test]
    async fn local_profile_cache_populates_returns_cached_and_invalidates_cleanly() {
        invalidate_local_profiles_cache();
        assert!(cached_local_profiles().is_none());

        let first = discover_local_profiles_fast();
        let cached = cached_local_profiles().expect("fast discovery must populate cache");
        assert_eq!(first, cached);

        let async_cat = discover_local_profiles_fast_async().await;
        assert_eq!(async_cat, first);

        invalidate_local_profiles_cache();
        assert!(cached_local_profiles().is_none());
    }
}
