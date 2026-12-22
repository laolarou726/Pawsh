//! Shared frozen data contracts for `pawsh-plugin-intellisense`.
//!
//! Defines dialect/platform/distro filters, declarative CLI command/subcommand/flag/argument
//! specifications, completion items, command usage signatures, and read-only session
//! environment snapshots consumed across `parser`, `env`, `specs`, `providers`, `engine`, and `popup`.

use std::collections::HashSet;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Shell Dialect, Target OS & Linux Distro Filters
// ---------------------------------------------------------------------------

/// Active interactive shell syntax dialect driving tokenization, escaping, and builtin selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShellDialect {
    /// POSIX-compatible shells (`bash`, `zsh`, `sh`, `dash`, `ash`, `ksh`, etc.).
    #[default]
    Posix,
    /// Fish shell (`fish`).
    Fish,
    /// Windows PowerShell or cross-platform PowerShell (`pwsh`, `powershell`).
    PowerShell,
    /// Windows Command Prompt (`cmd.exe`).
    Cmd,
}

impl ShellDialect {
    /// Infers the shell dialect from a resolved shell executable path/name and target OS.
    pub fn from_shell_program(program: Option<&str>, os: TargetOs) -> Self {
        if let Some(raw) = program {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
                let normalized = strip_windows_exec_ext(base);
                if normalized.eq_ignore_ascii_case("pwsh")
                    || normalized.eq_ignore_ascii_case("powershell")
                {
                    return Self::PowerShell;
                }
                if normalized.eq_ignore_ascii_case("cmd") {
                    return Self::Cmd;
                }
                if normalized.eq_ignore_ascii_case("fish") {
                    return Self::Fish;
                }
                if matches!(
                    normalized.to_ascii_lowercase().as_str(),
                    "bash"
                        | "zsh"
                        | "sh"
                        | "dash"
                        | "ash"
                        | "ksh"
                        | "mksh"
                        | "tcsh"
                        | "csh"
                        | "nu"
                        | "nushell"
                        | "elvish"
                        | "wsl"
                ) {
                    return Self::Posix;
                }
            }
        }
        match os {
            TargetOs::Windows => Self::PowerShell,
            TargetOs::Linux | TargetOs::MacOs | TargetOs::Bsd | TargetOs::Unknown => Self::Posix,
        }
    }

    /// Returns `true` when unquoted `\` acts as a character escape (POSIX/Fish) rather than a
    /// literal path separator (PowerShell/CMD).
    #[inline]
    pub const fn uses_backslash_escape(self) -> bool {
        matches!(self, Self::Posix | Self::Fish)
    }

    /// Primary unquoted escape character for this dialect.
    #[inline]
    pub const fn escape_char(self) -> char {
        match self {
            Self::Posix | Self::Fish => '\\',
            Self::PowerShell => '`',
            Self::Cmd => '^',
        }
    }

    /// Preferred filesystem path separator for this dialect.
    #[inline]
    pub const fn path_separator(self) -> char {
        match self {
            Self::PowerShell | Self::Cmd => '\\',
            Self::Posix | Self::Fish => '/',
        }
    }

    /// Returns `true` for native Windows shells (`PowerShell` / `Cmd`).
    #[inline]
    pub const fn is_windows_shell(self) -> bool {
        matches!(self, Self::PowerShell | Self::Cmd)
    }

    /// Returns the single-bit [`ShellMask`] corresponding to this dialect.
    #[inline]
    pub const fn mask(self) -> ShellMask {
        match self {
            Self::Posix => ShellMask::POSIX,
            Self::Fish => ShellMask::FISH,
            Self::PowerShell => ShellMask::POWERSHELL,
            Self::Cmd => ShellMask::CMD,
        }
    }

    /// Short canonical identifier for diagnostics and cache keys.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Posix => "posix",
            Self::Fish => "fish",
            Self::PowerShell => "powershell",
            Self::Cmd => "cmd",
        }
    }
}

/// Target operating system family for a local or remote terminal session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TargetOs {
    Linux,
    MacOs,
    Windows,
    Bsd,
    #[default]
    Unknown,
}

impl TargetOs {
    /// Compile-time local host operating system.
    #[inline]
    pub const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(any(
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )) {
            Self::Bsd
        } else {
            Self::Unknown
        }
    }

    /// Parses a `uname -s` output string into a [`TargetOs`].
    pub fn from_uname(uname_s: &str) -> Self {
        let lower = uname_s.trim().to_ascii_lowercase();
        if lower.starts_with("linux") {
            Self::Linux
        } else if lower.starts_with("darwin") {
            Self::MacOs
        } else if lower.contains("bsd") || lower.starts_with("dragonfly") {
            Self::Bsd
        } else if lower.starts_with("mingw")
            || lower.starts_with("msys")
            || lower.starts_with("cygwin")
            || lower.starts_with("windows")
        {
            Self::Windows
        } else {
            Self::Unknown
        }
    }

    #[inline]
    pub const fn is_unix(self) -> bool {
        matches!(self, Self::Linux | Self::MacOs | Self::Bsd)
    }

    #[inline]
    pub const fn is_case_insensitive_commands(self) -> bool {
        matches!(self, Self::Windows)
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::MacOs => "macos",
            Self::Windows => "windows",
            Self::Bsd => "bsd",
            Self::Unknown => "unknown",
        }
    }
}

/// Bitmask of target operating systems supported by a command specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OsMask(u8);

impl OsMask {
    pub const NONE: Self = Self(0);
    pub const LINUX: Self = Self(1 << 0);
    pub const MACOS: Self = Self(1 << 1);
    pub const WINDOWS: Self = Self(1 << 2);
    pub const BSD: Self = Self(1 << 3);
    pub const UNIX: Self = Self(Self::LINUX.0 | Self::MACOS.0 | Self::BSD.0);
    pub const ALL: Self = Self(Self::LINUX.0 | Self::MACOS.0 | Self::WINDOWS.0 | Self::BSD.0);

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Returns `true` if `os` is permitted by this mask.
    ///
    /// When `os == TargetOs::Unknown`, only `OsMask::ALL` matches so OS-specific commands
    /// (e.g. `winget`, `brew`, `systemctl`) do not leak into unprobed environments.
    #[inline]
    pub const fn contains(self, os: TargetOs) -> bool {
        if self.0 == Self::ALL.0 {
            return true;
        }
        let bit = match os {
            TargetOs::Linux => Self::LINUX.0,
            TargetOs::MacOs => Self::MACOS.0,
            TargetOs::Windows => Self::WINDOWS.0,
            TargetOs::Bsd => Self::BSD.0,
            TargetOs::Unknown => return false,
        };
        (self.0 & bit) != 0
    }
}

/// Linux distribution family detected from `/etc/os-release`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LinuxDistro {
    Arch,
    Debian,
    Ubuntu,
    Fedora,
    Rhel,
    Alpine,
    OpenSuse,
    NixOs,
    Gentoo,
    Other,
    #[default]
    Unknown,
}

impl LinuxDistro {
    /// Classifies a Linux distribution from `/etc/os-release` `ID` and `ID_LIKE` values.
    pub fn from_os_release(id: &str, id_like: &str) -> Self {
        if let Some(d) = classify_distro_token(id.trim()) {
            return d;
        }
        for tok in id_like.split_whitespace() {
            if let Some(d) = classify_distro_token(tok) {
                return d;
            }
        }
        if id.trim().is_empty() && id_like.trim().is_empty() {
            Self::Unknown
        } else {
            Self::Other
        }
    }

    /// Parses full `/etc/os-release` file text into a [`LinuxDistro`].
    pub fn parse_os_release_text(content: &str) -> Self {
        let mut id = "";
        let mut id_like = "";
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(val) = line.strip_prefix("ID=") {
                id = val.trim_matches(['"', '\'']);
            } else if let Some(val) = line.strip_prefix("ID_LIKE=") {
                id_like = val.trim_matches(['"', '\'']);
            }
        }
        Self::from_os_release(id, id_like)
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Arch => "arch",
            Self::Debian => "debian",
            Self::Ubuntu => "ubuntu",
            Self::Fedora => "fedora",
            Self::Rhel => "rhel",
            Self::Alpine => "alpine",
            Self::OpenSuse => "opensuse",
            Self::NixOs => "nixos",
            Self::Gentoo => "gentoo",
            Self::Other => "other",
            Self::Unknown => "unknown",
        }
    }
}

fn classify_distro_token(raw: &str) -> Option<LinuxDistro> {
    let lower = raw.trim_matches(['"', '\'']).to_ascii_lowercase();
    match lower.as_str() {
        "arch" | "archlinux" | "manjaro" | "endeavouros" | "cachyos" | "garuda" | "artix"
        | "steamos" => Some(LinuxDistro::Arch),
        "ubuntu" | "pop" | "linuxmint" | "elementary" | "zorin" | "neon" => {
            Some(LinuxDistro::Ubuntu)
        }
        "debian" | "kali" | "raspbian" | "parrot" | "devuan" | "mx" => Some(LinuxDistro::Debian),
        "fedora" | "nobara" | "bazzite" => Some(LinuxDistro::Fedora),
        "rhel" | "centos" | "rocky" | "almalinux" | "ol" | "amzn" | "scientific" => {
            Some(LinuxDistro::Rhel)
        }
        "alpine" | "postmarketos" => Some(LinuxDistro::Alpine),
        "opensuse" | "opensuse-tumbleweed" | "opensuse-leap" | "suse" | "sles" => {
            Some(LinuxDistro::OpenSuse)
        }
        "nixos" => Some(LinuxDistro::NixOs),
        "gentoo" | "funtoo" | "calculate" => Some(LinuxDistro::Gentoo),
        _ => None,
    }
}

/// Bitmask of Linux distribution families supported by a command specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DistroMask(u16);

impl DistroMask {
    pub const ARCH: Self = Self(1 << 0);
    pub const DEBIAN: Self = Self(1 << 1);
    pub const UBUNTU: Self = Self(1 << 2);
    pub const FEDORA: Self = Self(1 << 3);
    pub const RHEL: Self = Self(1 << 4);
    pub const ALPINE: Self = Self(1 << 5);
    pub const SUSE: Self = Self(1 << 6);
    pub const NIXOS: Self = Self(1 << 7);
    pub const GENTOO: Self = Self(1 << 8);

    pub const ARCH_FAMILY: Self = Self(Self::ARCH.0);
    pub const DEBIAN_FAMILY: Self = Self(Self::DEBIAN.0 | Self::UBUNTU.0);
    pub const RPM_FAMILY: Self = Self(Self::FEDORA.0 | Self::RHEL.0);
    pub const ALL: Self = Self(u16::MAX);

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns `true` if `distro` is permitted by this mask.
    ///
    /// `DistroMask::ALL` matches every distro (including `Unknown` and `Other`).
    /// Distro-restricted masks reject `Unknown`/`Other` so e.g. `apt` never appears on unknown distros.
    #[inline]
    pub const fn contains(self, distro: LinuxDistro) -> bool {
        if self.0 == Self::ALL.0 {
            return true;
        }
        let bit = match distro {
            LinuxDistro::Arch => Self::ARCH.0,
            LinuxDistro::Debian => Self::DEBIAN.0,
            LinuxDistro::Ubuntu => Self::UBUNTU.0,
            LinuxDistro::Fedora => Self::FEDORA.0,
            LinuxDistro::Rhel => Self::RHEL.0,
            LinuxDistro::Alpine => Self::ALPINE.0,
            LinuxDistro::OpenSuse => Self::SUSE.0,
            LinuxDistro::NixOs => Self::NIXOS.0,
            LinuxDistro::Gentoo => Self::GENTOO.0,
            LinuxDistro::Other | LinuxDistro::Unknown => return false,
        };
        (self.0 & bit) != 0
    }
}

/// Bitmask of shell dialects supported by a command or builtin specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShellMask(u8);

impl ShellMask {
    pub const POSIX: Self = Self(1 << 0);
    pub const FISH: Self = Self(1 << 1);
    pub const POWERSHELL: Self = Self(1 << 2);
    pub const CMD: Self = Self(1 << 3);
    pub const ALL: Self = Self(Self::POSIX.0 | Self::FISH.0 | Self::POWERSHELL.0 | Self::CMD.0);

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn contains(self, shell: ShellDialect) -> bool {
        (self.0 & shell.mask().0) != 0
    }
}

/// Composite OS, Linux distro, and shell compatibility filter for a [`CommandSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlatformFilter {
    pub os: OsMask,
    pub distro: DistroMask,
    pub shell: ShellMask,
}

impl PlatformFilter {
    pub const ALL: Self = Self {
        os: OsMask::ALL,
        distro: DistroMask::ALL,
        shell: ShellMask::ALL,
    };
    pub const LINUX: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::ALL,
        shell: ShellMask::ALL,
    };
    pub const MACOS: Self = Self {
        os: OsMask::MACOS,
        distro: DistroMask::ALL,
        shell: ShellMask::ALL,
    };
    pub const WINDOWS: Self = Self {
        os: OsMask::WINDOWS,
        distro: DistroMask::ALL,
        shell: ShellMask::ALL,
    };
    pub const UNIX: Self = Self {
        os: OsMask::UNIX,
        distro: DistroMask::ALL,
        shell: ShellMask::ALL,
    };
    pub const LINUX_OR_MACOS: Self = Self {
        os: OsMask::LINUX.union(OsMask::MACOS),
        distro: DistroMask::ALL,
        shell: ShellMask::ALL,
    };
    pub const DEBIAN_FAMILY: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::DEBIAN_FAMILY,
        shell: ShellMask::ALL,
    };
    pub const ARCH_FAMILY: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::ARCH_FAMILY,
        shell: ShellMask::ALL,
    };
    pub const RPM_FAMILY: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::RPM_FAMILY,
        shell: ShellMask::ALL,
    };
    pub const ALPINE: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::ALPINE,
        shell: ShellMask::ALL,
    };
    pub const SUSE: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::SUSE,
        shell: ShellMask::ALL,
    };
    pub const NIXOS: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::NIXOS,
        shell: ShellMask::ALL,
    };
    pub const GENTOO: Self = Self {
        os: OsMask::LINUX,
        distro: DistroMask::GENTOO,
        shell: ShellMask::ALL,
    };
    pub const POWERSHELL: Self = Self {
        os: OsMask::ALL,
        distro: DistroMask::ALL,
        shell: ShellMask::POWERSHELL,
    };
    pub const CMD: Self = Self {
        os: OsMask::WINDOWS,
        distro: DistroMask::ALL,
        shell: ShellMask::CMD,
    };
    pub const POSIX: Self = Self {
        os: OsMask::ALL,
        distro: DistroMask::ALL,
        shell: ShellMask::POSIX,
    };
    pub const FISH: Self = Self {
        os: OsMask::ALL,
        distro: DistroMask::ALL,
        shell: ShellMask::FISH,
    };

    #[inline]
    pub const fn with_os(mut self, os: OsMask) -> Self {
        self.os = os;
        self
    }

    #[inline]
    pub const fn with_distro(mut self, distro: DistroMask) -> Self {
        self.distro = distro;
        self
    }

    #[inline]
    pub const fn with_shell(mut self, shell: ShellMask) -> Self {
        self.shell = shell;
        self
    }

    /// Returns `true` when this filter allows the active `(os, distro, shell)` environment.
    #[inline]
    pub const fn matches(self, os: TargetOs, distro: LinuxDistro, shell: ShellDialect) -> bool {
        if !self.os.contains(os) || !self.shell.contains(shell) {
            return false;
        }
        if self.distro.0 == DistroMask::ALL.0 {
            return true;
        }
        matches!(os, TargetOs::Linux) && self.distro.contains(distro)
    }
}

// ---------------------------------------------------------------------------
// Completion Items, Signatures & Results
// ---------------------------------------------------------------------------

/// Semantic category of a completion suggestion (drives icons, badge tones, and ranking tiers).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Command,
    Builtin,
    Subcommand,
    Flag,
    ArgValue,
    Directory,
    File,
    GitRef,
    Target,
    Host,
    EnvVar,
    History,
}

impl CompletionKind {
    /// Returns `true` for filesystem path completions (`Directory` or `File`).
    #[inline]
    pub const fn is_path(self) -> bool {
        matches!(self, Self::Directory | Self::File)
    }

    /// Returns `true` for live dynamic contextual suggestions (paths, git refs, hosts, targets,
    /// env vars, enum values).
    #[inline]
    pub const fn is_live_context(self) -> bool {
        matches!(
            self,
            Self::Directory
                | Self::File
                | Self::GitRef
                | Self::Target
                | Self::Host
                | Self::EnvVar
                | Self::ArgValue
        )
    }

    /// Compact English fallback badge label.
    #[inline]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Command => "CMD",
            Self::Builtin => "SH",
            Self::Subcommand => "SUB",
            Self::Flag => "FLAG",
            Self::ArgValue => "VAL",
            Self::Directory => "DIR",
            Self::File => "FILE",
            Self::GitRef => "GIT",
            Self::Target => "TASK",
            Self::Host => "HOST",
            Self::EnvVar => "ENV",
            Self::History => "HIST",
        }
    }
}

/// A ranked completion item displayed in the cursor-anchored popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    /// Primary text shown in the popup row.
    pub label: String,
    /// Text inserted when accepted.
    pub insert_text: String,
    pub kind: CompletionKind,
    /// Optional argument hint or compact metadata chip (e.g. `<branch>`, `<path>`, `×5`).
    pub detail: Option<String>,
    /// Short human-readable explanation shown on the right column and docs strip.
    pub description: String,
    /// Combined fuzzy + contextual priority score (higher is better).
    pub score: i32,
    /// Character indices inside `label` matched against the active query.
    pub match_indices: Vec<usize>,
    /// Whether to append a trailing space after inserting `insert_text`.
    pub append_space: bool,
    /// When `true`, replaces the entire active simple command segment (e.g. full history entry).
    pub replace_segment: bool,
    /// Optional explicit byte offset in `line_before_cursor` where replacement begins
    /// (overrides token/segment start for sub-token edits such as `--flag=val`, `$VAR`, `>path`).
    pub replace_start_byte: Option<usize>,
    /// Optional provenance label (e.g. `"SSH"`, `"PATH"`, `"git"`, `"Cargo.toml"`).
    pub source_tag: Option<String>,
    /// Marks high-frequency / primary flags or entries prioritized in proactive hints.
    pub is_common: bool,
    /// Whether accepting this item should keep auto-trigger armed for chained completion.
    pub chains_next: bool,
    /// Optional alternate flag forms displayed in the docs strip (e.g. `"-m, --message"`).
    pub flag_aliases: Option<String>,
}

impl CompletionItem {
    /// Creates a completion item with sensible defaults.
    pub fn new(
        label: impl Into<String>,
        insert_text: impl Into<String>,
        kind: CompletionKind,
    ) -> Self {
        Self {
            label: label.into(),
            insert_text: insert_text.into(),
            kind,
            detail: None,
            description: String::new(),
            score: 0,
            match_indices: Vec::new(),
            append_space: !matches!(kind, CompletionKind::Directory | CompletionKind::History),
            replace_segment: matches!(kind, CompletionKind::History),
            replace_start_byte: None,
            source_tag: None,
            is_common: false,
            chains_next: matches!(kind, CompletionKind::Directory),
            flag_aliases: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_optional_detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail;
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub const fn with_score(mut self, score: i32) -> Self {
        self.score = score;
        self
    }

    pub const fn with_append_space(mut self, append_space: bool) -> Self {
        self.append_space = append_space;
        self
    }

    pub const fn with_replace_segment(mut self, replace_segment: bool) -> Self {
        self.replace_segment = replace_segment;
        self
    }

    pub const fn with_replace_start_byte(mut self, byte: Option<usize>) -> Self {
        self.replace_start_byte = byte;
        self
    }

    pub fn with_source_tag(mut self, tag: impl Into<String>) -> Self {
        self.source_tag = Some(tag.into());
        self
    }

    pub const fn with_common(mut self, is_common: bool) -> Self {
        self.is_common = is_common;
        self
    }

    pub const fn with_chains_next(mut self, chains_next: bool) -> Self {
        self.chains_next = chains_next;
        self
    }

    pub fn with_flag_aliases(mut self, aliases: impl Into<String>) -> Self {
        self.flag_aliases = Some(aliases.into());
        self
    }
}

/// Active positional or flag parameter hint highlighted in the popup signature strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveParamHint {
    pub name: String,
    pub description: String,
    pub required: bool,
    pub flag_label: Option<String>,
}

/// Live usage signature and contextual header rendered at the top of the completion popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSignature {
    /// Active command/subcommand path (e.g. `"git checkout"` or `"docker compose up"`).
    pub command_path: String,
    /// Concise syntax overview (e.g. `"git checkout [flags] <branch> [-- <path>...]"`).
    pub syntax: String,
    /// Highlighted parameter currently being filled by the cursor.
    pub active_param: Option<ActiveParamHint>,
    /// Subtle context indicator (e.g. `"~/projects/Pawsh"` or `"SSH • /srv/app"`).
    pub context_label: Option<String>,
}

/// Unified output returned by the IntelliSense engine for a cursor snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompletionResult {
    pub items: Vec<CompletionItem>,
    pub signature: Option<CommandSignature>,
    /// `true` when an async background probe/fetch is in flight and will refresh results shortly.
    pub loading: bool,
}

impl CompletionResult {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.signature.is_none()
    }

    #[inline]
    pub fn has_selectable_items(&self) -> bool {
        !self.items.is_empty()
    }

    #[inline]
    pub fn is_signature_only(&self) -> bool {
        self.items.is_empty() && self.signature.is_some()
    }
}

// ---------------------------------------------------------------------------
// Declarative Command, Subcommand, Flag & Argument Spec Schema
// ---------------------------------------------------------------------------

/// A single enumerated value completion for a flag or positional argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnumValue {
    pub value: &'static str,
    pub description: &'static str,
}

impl EnumValue {
    pub const fn new(value: &'static str, description: &'static str) -> Self {
        Self { value, description }
    }
}

/// Dynamic live-state provider key referenced by [`ValueSource::Dynamic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DynamicProviderKind {
    GitBranches,
    GitTags,
    GitRemotes,
    GitRefs,
    GitModifiedFiles,
    GitStashes,
    SshHosts,
    CargoPackages,
    CargoBins,
    CargoExamples,
    CargoFeatures,
    NpmScripts,
    MakeTargets,
    JustRecipes,
    DockerComposeServices,
    KubeContexts,
    KubeNamespaces,
    SystemdUnits,
    Signals,
    EnvVars,
    ShellCommands,
}

/// Describes what completions are valid for a flag value or positional parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueSource {
    /// Freeform user text (e.g. commit message, search regex): shows parameter signature hint only.
    Freeform,
    /// Fixed set of enumerated values with descriptions.
    Enum(&'static [EnumValue]),
    /// Local or remote filesystem paths.
    Path {
        dirs_only: bool,
        extensions: &'static [&'static str],
    },
    /// Live dynamic contextual provider (Git, SSH, Cargo, npm, Make, etc.).
    Dynamic(DynamicProviderKind),
    /// Union of multiple value sources (e.g. Git branches OR modified files).
    AnyOf(&'static [ValueSource]),
}

impl ValueSource {
    pub const PATH_ANY: Self = Self::Path {
        dirs_only: false,
        extensions: &[],
    };

    pub const PATH_DIRS: Self = Self::Path {
        dirs_only: true,
        extensions: &[],
    };

    pub const fn path_with_extensions(extensions: &'static [&'static str]) -> Self {
        Self::Path {
            dirs_only: false,
            extensions,
        }
    }

    /// Returns `true` if this value source directly or transitively accepts filesystem paths.
    pub const fn expects_path(self) -> bool {
        match self {
            Self::Path { .. } => true,
            Self::AnyOf(sources) => {
                let mut i = 0;
                while i < sources.len() {
                    if sources[i].expects_path() {
                        return true;
                    }
                    i += 1;
                }
                false
            }
            Self::Freeform | Self::Enum(_) | Self::Dynamic(_) => false,
        }
    }

    /// Returns `true` if every path source inside `self` requires directories only.
    pub const fn dirs_only(self) -> bool {
        match self {
            Self::Path { dirs_only, .. } => dirs_only,
            Self::AnyOf(sources) => {
                let mut saw_path = false;
                let mut i = 0;
                while i < sources.len() {
                    if sources[i].expects_path() {
                        saw_path = true;
                        if !sources[i].dirs_only() {
                            return false;
                        }
                    }
                    i += 1;
                }
                saw_path
            }
            Self::Freeform | Self::Enum(_) | Self::Dynamic(_) => false,
        }
    }

    #[inline]
    pub const fn is_freeform(self) -> bool {
        matches!(self, Self::Freeform)
    }
}

/// Specification for a positional parameter or flag value argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArgSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub required: bool,
    pub variadic: bool,
    pub source: ValueSource,
}

impl ArgSpec {
    pub const fn required(
        name: &'static str,
        description: &'static str,
        source: ValueSource,
    ) -> Self {
        Self {
            name,
            description,
            required: true,
            variadic: false,
            source,
        }
    }

    pub const fn optional(
        name: &'static str,
        description: &'static str,
        source: ValueSource,
    ) -> Self {
        Self {
            name,
            description,
            required: false,
            variadic: false,
            source,
        }
    }

    pub const fn variadic(
        name: &'static str,
        description: &'static str,
        required: bool,
        source: ValueSource,
    ) -> Self {
        Self {
            name,
            description,
            required,
            variadic: true,
            source,
        }
    }

    pub const fn path(name: &'static str, description: &'static str, dirs_only: bool) -> Self {
        Self {
            name,
            description,
            required: false,
            variadic: true,
            source: ValueSource::Path {
                dirs_only,
                extensions: &[],
            },
        }
    }
}

/// Specification for a single CLI option flag (short, long, value type, repeatability, conflicts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagSpec {
    pub short: Option<&'static str>,
    pub long: Option<&'static str>,
    pub value: Option<ArgSpec>,
    pub repeatable: bool,
    pub common: bool,
    pub conflicts_with: &'static [&'static str],
    pub description: &'static str,
}

impl FlagSpec {
    pub const fn new(
        short: Option<&'static str>,
        long: Option<&'static str>,
        value: Option<ArgSpec>,
        description: &'static str,
    ) -> Self {
        Self {
            short,
            long,
            value,
            repeatable: false,
            common: false,
            conflicts_with: &[],
            description,
        }
    }

    pub const fn bool_flag(
        short: Option<&'static str>,
        long: Option<&'static str>,
        description: &'static str,
    ) -> Self {
        Self::new(short, long, None, description)
    }

    pub const fn long_only(long: &'static str, description: &'static str) -> Self {
        Self::new(None, Some(long), None, description)
    }

    pub const fn short_only(short: &'static str, description: &'static str) -> Self {
        Self::new(Some(short), None, None, description)
    }

    pub const fn with_value(
        short: Option<&'static str>,
        long: Option<&'static str>,
        value: ArgSpec,
        description: &'static str,
    ) -> Self {
        Self::new(short, long, Some(value), description)
    }

    #[inline]
    pub const fn common(mut self) -> Self {
        self.common = true;
        self
    }

    #[inline]
    pub const fn repeatable(mut self) -> Self {
        self.repeatable = true;
        self
    }

    #[inline]
    pub const fn conflicts_with(mut self, conflicts: &'static [&'static str]) -> Self {
        self.conflicts_with = conflicts;
        self
    }

    /// Preferred canonical display token (`--long` if present, otherwise `-s`).
    #[inline]
    pub const fn primary_token(&self) -> &'static str {
        if let Some(long) = self.long {
            long
        } else if let Some(short) = self.short {
            short
        } else {
            ""
        }
    }

    /// Returns `true` when this flag consumes a following argument value.
    #[inline]
    pub const fn takes_value(&self) -> bool {
        self.value.is_some()
    }

    /// Returns `true` if `token` equals either the short or long form of this flag.
    #[inline]
    pub fn matches_token(&self, token: &str) -> bool {
        self.short == Some(token) || self.long == Some(token)
    }

    /// Returns `true` if this flag has a single-letter short form matching `'-'` + `ch`.
    #[inline]
    pub fn matches_short_char(&self, ch: char) -> bool {
        if let Some(s) = self.short {
            let mut chars = s.chars();
            chars.next() == Some('-') && chars.next() == Some(ch) && chars.next().is_none()
        } else {
            false
        }
    }
}

/// Specification for a CLI subcommand (supports arbitrary nesting such as `git stash push`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubcommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub subcommands: &'static [SubcommandSpec],
    pub flags: &'static [FlagSpec],
    pub args: &'static [ArgSpec],
}

impl SubcommandSpec {
    pub const fn simple(
        name: &'static str,
        description: &'static str,
        flags: &'static [FlagSpec],
    ) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            subcommands: &[],
            flags,
            args: &[],
        }
    }

    pub const fn with_args(
        name: &'static str,
        description: &'static str,
        flags: &'static [FlagSpec],
        args: &'static [ArgSpec],
    ) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            subcommands: &[],
            flags,
            args,
        }
    }

    pub const fn with_nested(
        name: &'static str,
        description: &'static str,
        flags: &'static [FlagSpec],
        subcommands: &'static [SubcommandSpec],
    ) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            subcommands,
            flags,
            args: &[],
        }
    }

    #[inline]
    pub const fn with_aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    #[inline]
    pub fn matches_token(&self, token: &str) -> bool {
        self.name == token || self.aliases.contains(&token)
    }

    pub const fn expects_path(&self) -> bool {
        let mut i = 0;
        while i < self.args.len() {
            if self.args[i].source.expects_path() {
                return true;
            }
            i += 1;
        }
        false
    }

    pub const fn dirs_only(&self) -> bool {
        let mut saw_path = false;
        let mut i = 0;
        while i < self.args.len() {
            if self.args[i].source.expects_path() {
                saw_path = true;
                if !self.args[i].source.dirs_only() {
                    return false;
                }
            }
            i += 1;
        }
        saw_path
    }
}

/// Specification for a top-level executable command or shell builtin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub platform: PlatformFilter,
    pub is_builtin: bool,
    pub subcommands: &'static [SubcommandSpec],
    pub flags: &'static [FlagSpec],
    pub args: &'static [ArgSpec],
}

impl CommandSpec {
    pub const fn new(name: &'static str, description: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            platform: PlatformFilter::ALL,
            is_builtin: false,
            subcommands: &[],
            flags: &[],
            args: &[],
        }
    }

    pub const fn builtin(
        name: &'static str,
        description: &'static str,
        platform: PlatformFilter,
    ) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            platform,
            is_builtin: true,
            subcommands: &[],
            flags: &[],
            args: &[],
        }
    }

    #[inline]
    pub const fn with_platform(mut self, platform: PlatformFilter) -> Self {
        self.platform = platform;
        self
    }

    #[inline]
    pub const fn with_aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }

    #[inline]
    pub const fn with_subcommands(mut self, subcommands: &'static [SubcommandSpec]) -> Self {
        self.subcommands = subcommands;
        self
    }

    #[inline]
    pub const fn with_flags(mut self, flags: &'static [FlagSpec]) -> Self {
        self.flags = flags;
        self
    }

    #[inline]
    pub const fn with_args(mut self, args: &'static [ArgSpec]) -> Self {
        self.args = args;
        self
    }

    /// Matches primary name or alias (stripping path prefix and Windows executable extensions).
    pub fn matches_token(&self, token: &str) -> bool {
        let base = token.rsplit(['/', '\\']).next().unwrap_or(token);
        let normalized = strip_windows_exec_ext(base);
        self.name.eq_ignore_ascii_case(normalized)
            || self
                .aliases
                .iter()
                .any(|a| a.eq_ignore_ascii_case(normalized))
    }

    pub const fn expects_path(&self) -> bool {
        let mut i = 0;
        while i < self.args.len() {
            if self.args[i].source.expects_path() {
                return true;
            }
            i += 1;
        }
        false
    }

    pub const fn dirs_only(&self) -> bool {
        let mut saw_path = false;
        let mut i = 0;
        while i < self.args.len() {
            if self.args[i].source.expects_path() {
                saw_path = true;
                if !self.args[i].source.dirs_only() {
                    return false;
                }
            }
            i += 1;
        }
        saw_path
    }
}

// ---------------------------------------------------------------------------
// Read-Only Session Environment Snapshot (Consumed by Engine, Specs & Providers)
// ---------------------------------------------------------------------------

/// Lifecycle state of asynchronous environment/PATH capability probing for a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProbeState {
    #[default]
    Unprobed,
    Probing,
    Ready,
    Fallback,
}

/// An installed executable discovered on `$PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathExecutable {
    /// Canonical command name typed by the user (without `.exe`/`.cmd`/`.bat` on Windows).
    pub name: Arc<str>,
    /// Optional resolved full executable path.
    pub full_path: Option<Arc<str>>,
}

/// A discovered environment variable with optional secret-safe value preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvVarEntry {
    pub name: Arc<str>,
    pub preview: Option<Arc<str>>,
}

/// Immutable read-only snapshot of the active session's OS, distro, shell, PATH executables,
/// builtins, and environment variables.
#[derive(Clone, Debug)]
pub struct SessionEnvSnapshot {
    pub os: TargetOs,
    pub distro: LinuxDistro,
    pub shell: ShellDialect,
    pub is_local: bool,
    pub is_remote_or_wsl: bool,
    pub probe_state: ProbeState,
    pub has_probed_path: bool,
    /// Lowercased (when `os.is_case_insensitive_commands()`) or exact set of installed commands.
    pub available_commands: Arc<HashSet<String>>,
    /// Sorted, deduplicated executables discovered in `$PATH`.
    pub executables: Arc<[PathExecutable]>,
    /// Shell builtin command names for `self.shell`.
    pub builtins: &'static [&'static str],
    /// Cached environment variables (names + redacted/short previews).
    pub env_vars: Arc<[EnvVarEntry]>,
    pub revision: u64,
}

impl SessionEnvSnapshot {
    /// Constructs a default unprobed snapshot for a local session.
    pub fn local_default() -> Self {
        let os = TargetOs::current();
        let shell = ShellDialect::from_shell_program(None, os);
        Self {
            os,
            distro: LinuxDistro::Unknown,
            shell,
            is_local: true,
            is_remote_or_wsl: false,
            probe_state: ProbeState::Unprobed,
            has_probed_path: false,
            available_commands: Arc::new(HashSet::new()),
            executables: Arc::from([]),
            builtins: &[],
            env_vars: Arc::from([]),
            revision: 0,
        }
    }

    /// Constructs a default unprobed snapshot for a remote SSH/container/WSL session.
    pub fn remote_default() -> Self {
        Self {
            os: TargetOs::Unknown,
            distro: LinuxDistro::Unknown,
            shell: ShellDialect::Posix,
            is_local: false,
            is_remote_or_wsl: true,
            probe_state: ProbeState::Unprobed,
            has_probed_path: false,
            available_commands: Arc::new(HashSet::new()),
            executables: Arc::from([]),
            builtins: &[],
            env_vars: Arc::from([]),
            revision: 0,
        }
    }

    /// Returns `true` if `cmd_name` is a builtin for the active shell.
    pub fn is_builtin(&self, cmd_name: &str) -> bool {
        if self.os.is_case_insensitive_commands() || self.shell.is_windows_shell() {
            self.builtins
                .iter()
                .any(|b| b.eq_ignore_ascii_case(cmd_name))
        } else {
            self.builtins.contains(&cmd_name)
        }
    }

    /// Returns `true` if `cmd_name` is known to be runnable in this session.
    ///
    /// When PATH probing has not yet completed (`!self.has_probed_path`), conservatively returns
    /// `true` so startup completions still work while platform/distro filters remain enforced.
    pub fn is_command_available(&self, cmd_name: &str) -> bool {
        let base = cmd_name.rsplit(['/', '\\']).next().unwrap_or(cmd_name);
        let normalized = strip_windows_exec_ext(base);
        if self.is_builtin(normalized) {
            return true;
        }
        if !self.has_probed_path {
            return true;
        }
        if self.os.is_case_insensitive_commands() {
            self.available_commands
                .contains(&normalized.to_ascii_lowercase())
        } else {
            self.available_commands.contains(normalized)
        }
    }

    /// Returns `true` if `spec` is appropriate for this session's OS, distro, shell, and PATH.
    pub fn allows_spec(&self, spec: &CommandSpec) -> bool {
        if !spec.platform.matches(self.os, self.distro, self.shell) {
            return false;
        }
        if spec.is_builtin {
            return true;
        }
        if !self.has_probed_path {
            return true;
        }
        self.is_command_available(spec.name)
            || spec.aliases.iter().any(|a| self.is_command_available(a))
    }
}

/// Strips Windows executable suffixes (`.exe`, `.cmd`, `.bat`, `.ps1`, `.com`) case-insensitively.
#[inline]
pub fn strip_windows_exec_ext(name: &str) -> &str {
    let bytes = name.as_bytes();
    if bytes.len() > 4 {
        let tail = &bytes[bytes.len() - 4..];
        if tail.eq_ignore_ascii_case(b".exe")
            || tail.eq_ignore_ascii_case(b".cmd")
            || tail.eq_ignore_ascii_case(b".bat")
            || tail.eq_ignore_ascii_case(b".ps1")
            || tail.eq_ignore_ascii_case(b".com")
        {
            // Safe: `tail` matched 4 pure ASCII bytes, so `bytes.len() - 4` is a UTF-8 boundary.
            return &name[..bytes.len() - 4];
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_dialect_inference_and_escape_properties() {
        assert_eq!(
            ShellDialect::from_shell_program(
                Some("C:\\Program Files\\PowerShell\\7\\pwsh.exe"),
                TargetOs::Windows
            ),
            ShellDialect::PowerShell
        );
        assert_eq!(
            ShellDialect::from_shell_program(
                Some("C:\\Windows\\System32\\cmd.exe"),
                TargetOs::Windows
            ),
            ShellDialect::Cmd
        );
        assert_eq!(
            ShellDialect::from_shell_program(Some("/usr/bin/fish"), TargetOs::Linux),
            ShellDialect::Fish
        );
        assert_eq!(
            ShellDialect::from_shell_program(Some("/bin/zsh"), TargetOs::MacOs),
            ShellDialect::Posix
        );
        assert_eq!(
            ShellDialect::from_shell_program(None, TargetOs::Windows),
            ShellDialect::PowerShell
        );
        assert!(ShellDialect::Posix.uses_backslash_escape());
        assert!(ShellDialect::Fish.uses_backslash_escape());
        assert!(!ShellDialect::PowerShell.uses_backslash_escape());
        assert!(!ShellDialect::Cmd.uses_backslash_escape());
        assert_eq!(ShellDialect::PowerShell.path_separator(), '\\');
        assert_eq!(ShellDialect::Posix.path_separator(), '/');
        assert_eq!(strip_windows_exec_ext("pwsh.EXE"), "pwsh");
        assert_eq!(strip_windows_exec_ext("中文ab"), "中文ab");
        assert_eq!(strip_windows_exec_ext("中文.exe"), "中文");
        assert_eq!(strip_windows_exec_ext("🚀a"), "🚀a");
    }

    #[test]
    fn platform_and_distro_filters_prevent_cross_os_and_cross_distro_leaks() {
        // `apt` (Debian family) must NEVER match Arch, macOS, Windows, Alpine, or Unknown.
        assert!(PlatformFilter::DEBIAN_FAMILY.matches(
            TargetOs::Linux,
            LinuxDistro::Ubuntu,
            ShellDialect::Posix
        ));
        assert!(PlatformFilter::DEBIAN_FAMILY.matches(
            TargetOs::Linux,
            LinuxDistro::Debian,
            ShellDialect::Fish
        ));
        assert!(!PlatformFilter::DEBIAN_FAMILY.matches(
            TargetOs::Linux,
            LinuxDistro::Arch,
            ShellDialect::Posix
        ));
        assert!(!PlatformFilter::DEBIAN_FAMILY.matches(
            TargetOs::MacOs,
            LinuxDistro::Unknown,
            ShellDialect::Posix
        ));
        assert!(!PlatformFilter::DEBIAN_FAMILY.matches(
            TargetOs::Windows,
            LinuxDistro::Unknown,
            ShellDialect::PowerShell
        ));
        assert!(!PlatformFilter::DEBIAN_FAMILY.matches(
            TargetOs::Unknown,
            LinuxDistro::Unknown,
            ShellDialect::Posix
        ));

        // `pacman` matches Arch only.
        assert!(PlatformFilter::ARCH_FAMILY.matches(
            TargetOs::Linux,
            LinuxDistro::Arch,
            ShellDialect::Posix
        ));
        assert!(!PlatformFilter::ARCH_FAMILY.matches(
            TargetOs::Linux,
            LinuxDistro::Debian,
            ShellDialect::Posix
        ));

        // Portable commands match even Unknown OS.
        assert!(PlatformFilter::ALL.matches(
            TargetOs::Unknown,
            LinuxDistro::Unknown,
            ShellDialect::Posix
        ));
    }

    #[test]
    fn os_release_parsing_recognizes_major_distros_and_derivatives() {
        let arch = "NAME=\"Arch Linux\"\nID=arch\n";
        assert_eq!(LinuxDistro::parse_os_release_text(arch), LinuxDistro::Arch);

        let cachy = "NAME=\"CachyOS\"\nID=cachyos\nID_LIKE=arch\n";
        assert_eq!(LinuxDistro::parse_os_release_text(cachy), LinuxDistro::Arch);

        let mint = "NAME=\"Linux Mint\"\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(
            LinuxDistro::parse_os_release_text(mint),
            LinuxDistro::Ubuntu
        );

        let rocky = "ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n";
        assert_eq!(LinuxDistro::parse_os_release_text(rocky), LinuxDistro::Rhel);

        let alpine = "ID=alpine\n";
        assert_eq!(
            LinuxDistro::parse_os_release_text(alpine),
            LinuxDistro::Alpine
        );
    }

    #[test]
    fn session_env_snapshot_allows_spec_respects_platform_builtins_and_probed_path() {
        let mut avail = HashSet::new();
        avail.insert("pacman".to_string());
        avail.insert("git".to_string());
        let env = SessionEnvSnapshot {
            os: TargetOs::Linux,
            distro: LinuxDistro::Arch,
            shell: ShellDialect::Posix,
            is_local: true,
            is_remote_or_wsl: false,
            probe_state: ProbeState::Ready,
            has_probed_path: true,
            available_commands: Arc::new(avail),
            executables: Arc::from([]),
            builtins: &["cd", "export"],
            env_vars: Arc::from([]),
            revision: 1,
        };

        let apt =
            CommandSpec::new("apt", "Debian pkg").with_platform(PlatformFilter::DEBIAN_FAMILY);
        let pacman =
            CommandSpec::new("pacman", "Arch pkg").with_platform(PlatformFilter::ARCH_FAMILY);
        let docker = CommandSpec::new("docker", "Container CLI");
        let cd = CommandSpec::builtin("cd", "Change dir", PlatformFilter::ALL);

        assert!(!env.allows_spec(&apt));
        assert!(env.allows_spec(&pacman));
        assert!(!env.allows_spec(&docker));
        assert!(env.allows_spec(&cd));
    }
}
