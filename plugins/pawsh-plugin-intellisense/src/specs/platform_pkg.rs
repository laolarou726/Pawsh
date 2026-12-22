//! OS- and Linux-distro-strict package manager and platform-native command specifications.
//!
//! Every entry in this module carries an explicit [`PlatformFilter`] so distro- or OS-specific
//! commands (`apt`, `pacman`, `dnf`, `apk`, `zypper`, `brew`, `winget`, `open`, etc.) never leak
//! into incompatible local or remote sessions.

use crate::types::{
    ArgSpec, CommandSpec, EnumValue, FlagSpec, PlatformFilter, SubcommandSpec, ValueSource,
};

// ---------------------------------------------------------------------------
// Shared Value Sources & Argument Specs
// ---------------------------------------------------------------------------

const PKG_ARG_REQ: ArgSpec =
    ArgSpec::variadic("package", "Package name(s)", true, ValueSource::Freeform);
const PKG_ARG_OPT: ArgSpec =
    ArgSpec::variadic("package", "Package name(s)", false, ValueSource::Freeform);
const QUERY_ARG_REQ: ArgSpec =
    ArgSpec::required("query", "Search query or pattern", ValueSource::Freeform);
const QUERY_ARG_OPT: ArgSpec =
    ArgSpec::optional("query", "Search query or pattern", ValueSource::Freeform);
const PATH_ARG_REQ: ArgSpec = ArgSpec::variadic(
    "path",
    "Target file or directory path",
    true,
    ValueSource::PATH_ANY,
);
const PATH_ARG_OPT: ArgSpec = ArgSpec::variadic(
    "path",
    "Target file or directory path",
    false,
    ValueSource::PATH_ANY,
);
const DIR_ARG_REQ: ArgSpec = ArgSpec::required("dir", "Directory path", ValueSource::PATH_DIRS);
const FILE_ARG_REQ: ArgSpec = ArgSpec::required("file", "File path", ValueSource::PATH_ANY);
const DEB_ARG_REQ: ArgSpec = ArgSpec::required(
    "deb-file",
    "Debian package archive (.deb)",
    ValueSource::path_with_extensions(&["deb"]),
);
const RPM_ARG_REQ: ArgSpec = ArgSpec::required(
    "rpm-file",
    "RPM package archive (.rpm)",
    ValueSource::path_with_extensions(&["rpm"]),
);

const COLOR_AUTO_ENUM: &[EnumValue] = &[
    EnumValue::new("always", "Always emit ANSI color output"),
    EnumValue::new("auto", "Enable color when writing to a terminal"),
    EnumValue::new("never", "Disable color output"),
];

const WINGET_SOURCE_ENUM: &[EnumValue] = &[
    EnumValue::new(
        "winget",
        "Official Windows Package Manager community repository",
    ),
    EnumValue::new("msstore", "Microsoft Store catalog"),
];

const WSL_VERSION_ENUM: &[EnumValue] = &[
    EnumValue::new("1", "WSL 1 translation layer"),
    EnumValue::new("2", "WSL 2 lightweight Linux VM"),
];

const TASKLIST_FORMAT_ENUM: &[EnumValue] = &[
    EnumValue::new("TABLE", "Aligned table output"),
    EnumValue::new("LIST", "Key-value list output"),
    EnumValue::new("CSV", "Comma-separated values"),
];

const PBOARD_ENUM: &[EnumValue] = &[
    EnumValue::new("general", "Default system clipboard"),
    EnumValue::new("ruler", "Ruler pasteboard"),
    EnumValue::new("find", "Find pasteboard"),
    EnumValue::new("font", "Font pasteboard"),
];

const PBPASTE_PREFER_ENUM: &[EnumValue] = &[
    EnumValue::new("txt", "Prefer plain text"),
    EnumValue::new("rtf", "Prefer Rich Text Format"),
    EnumValue::new("ps", "Prefer PostScript"),
];

// ---------------------------------------------------------------------------
// Debian / Ubuntu Family (`apt`, `apt-get`, `apt-cache`, `dpkg`)
// ---------------------------------------------------------------------------

const APT_COMMON_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(Some("-y"), Some("--yes"), "Assume yes to all prompts").common(),
    FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Reduce output verbosity"),
    FlagSpec::long_only(
        "--no-install-recommends",
        "Do not install recommended packages",
    ),
    FlagSpec::bool_flag(
        Some("-f"),
        Some("--fix-broken"),
        "Attempt to correct broken dependencies",
    ),
    FlagSpec::bool_flag(
        Some("-s"),
        Some("--dry-run"),
        "Simulate actions without modifying system",
    ),
];

const APT_INSTALL_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(Some("-y"), Some("--yes"), "Assume yes to all prompts").common(),
    FlagSpec::long_only(
        "--no-install-recommends",
        "Do not install recommended packages",
    )
    .common(),
    FlagSpec::long_only(
        "--reinstall",
        "Reinstall packages that are already installed",
    ),
    FlagSpec::bool_flag(Some("-f"), Some("--fix-broken"), "Fix broken dependencies"),
    FlagSpec::bool_flag(Some("-s"), Some("--dry-run"), "Simulate installation"),
];

const APT_LIST_FLAGS: &[FlagSpec] = &[
    FlagSpec::long_only("--installed", "List installed packages").common(),
    FlagSpec::long_only("--upgradable", "List upgradable packages").common(),
    FlagSpec::long_only("--all-versions", "Show all available versions"),
];

const APT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("update", "Update package index lists", APT_COMMON_FLAGS),
    SubcommandSpec::simple("upgrade", "Upgrade installed packages", APT_COMMON_FLAGS),
    SubcommandSpec::simple(
        "full-upgrade",
        "Upgrade packages, removing/installing dependencies as needed",
        APT_COMMON_FLAGS,
    ),
    SubcommandSpec::with_args(
        "install",
        "Install or upgrade packages",
        APT_INSTALL_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "reinstall",
        "Reinstall already installed packages",
        APT_INSTALL_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove packages while keeping configuration files",
        APT_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "purge",
        "Remove packages and their configuration files",
        APT_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple(
        "autoremove",
        "Remove automatically installed unused dependencies",
        APT_COMMON_FLAGS,
    ),
    SubcommandSpec::with_args(
        "search",
        "Search package names and descriptions",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "show",
        "Display detailed metadata for packages",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "list",
        "List packages matching criteria",
        APT_LIST_FLAGS,
        &[QUERY_ARG_OPT],
    ),
    SubcommandSpec::simple("edit-sources", "Edit APT sources list", &[]),
    SubcommandSpec::with_args(
        "satisfy",
        "Satisfy dependency strings",
        APT_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
];

const APT_GET_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "update",
        "Resynchronize package index files",
        APT_COMMON_FLAGS,
    ),
    SubcommandSpec::simple(
        "upgrade",
        "Install newest versions of installed packages",
        APT_COMMON_FLAGS,
    ),
    SubcommandSpec::simple(
        "dist-upgrade",
        "Smartly handle changing dependencies",
        APT_COMMON_FLAGS,
    ),
    SubcommandSpec::with_args(
        "install",
        "Install or upgrade packages",
        APT_INSTALL_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove packages",
        APT_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "purge",
        "Remove packages and configuration files",
        APT_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple(
        "autoremove",
        "Remove unused automatic dependencies",
        APT_COMMON_FLAGS,
    ),
    SubcommandSpec::simple(
        "clean",
        "Erase local repository of retrieved package files",
        &[],
    ),
    SubcommandSpec::simple("autoclean", "Remove obsolete downloaded package files", &[]),
    SubcommandSpec::simple("check", "Verify package cache and broken dependencies", &[]),
    SubcommandSpec::with_args("source", "Fetch source packages", &[], &[PKG_ARG_REQ]),
    SubcommandSpec::with_args(
        "build-dep",
        "Install build dependencies for packages",
        APT_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
];

const APT_CACHE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "search",
        "Perform full-text search across package lists",
        &[
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--names-only"),
                "Search only package names",
            )
            .common(),
            FlagSpec::bool_flag(Some("-f"), Some("--full"), "Print full package records"),
        ],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "show",
        "Display readable package records",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "policy",
        "Show package priority and repository policy",
        &[],
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args("depends", "List package dependencies", &[], &[PKG_ARG_REQ]),
    SubcommandSpec::with_args("rdepends", "List reverse dependencies", &[], &[PKG_ARG_REQ]),
    SubcommandSpec::with_args(
        "pkgnames",
        "List names of all packages in cache",
        &[],
        &[QUERY_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "madison",
        "Show available versions in tabular format",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple("stats", "Display statistics about the package cache", &[]),
];

const DPKG_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-i"),
        Some("--install"),
        DEB_ARG_REQ,
        "Install a .deb package file",
    )
    .common(),
    FlagSpec::with_value(
        Some("-r"),
        Some("--remove"),
        PKG_ARG_REQ,
        "Remove an installed package",
    )
    .common(),
    FlagSpec::with_value(
        Some("-P"),
        Some("--purge"),
        PKG_ARG_REQ,
        "Purge package and config files",
    ),
    FlagSpec::bool_flag(
        Some("-l"),
        Some("--list"),
        "List installed packages matching pattern",
    )
    .common(),
    FlagSpec::with_value(
        Some("-L"),
        Some("--listfiles"),
        PKG_ARG_REQ,
        "List files installed by package",
    ),
    FlagSpec::with_value(
        Some("-S"),
        Some("--search"),
        QUERY_ARG_REQ,
        "Find package owning a file path",
    ),
    FlagSpec::with_value(
        Some("-s"),
        Some("--status"),
        PKG_ARG_REQ,
        "Report status of specified package",
    ),
    FlagSpec::long_only("--configure", "Configure unpacked packages"),
    FlagSpec::long_only("--print-architecture", "Print target Debian architecture"),
];

// ---------------------------------------------------------------------------
// Arch Family (`pacman`, `yay`, `paru`, `makepkg`)
// ---------------------------------------------------------------------------

const PACMAN_FLAGS: &[FlagSpec] = &[
    FlagSpec::short_only("-S", "Sync and install packages from repositories")
        .common()
        .conflicts_with(&["-R", "-Rns", "-Q", "-U"]),
    FlagSpec::short_only("-Syu", "Synchronize package databases and upgrade system")
        .common()
        .conflicts_with(&["-R", "-Rns", "-Q", "-U"]),
    FlagSpec::short_only("-Sy", "Refresh package databases"),
    FlagSpec::short_only("-Su", "Upgrade out-of-date packages"),
    FlagSpec::short_only("-Ss", "Search remote repositories for packages").common(),
    FlagSpec::short_only("-Si", "Display information about remote packages"),
    FlagSpec::short_only("-Sc", "Remove old packages from cache"),
    FlagSpec::short_only("-Scc", "Remove all files from cache"),
    FlagSpec::short_only("-R", "Remove packages").conflicts_with(&["-S", "-Syu", "-Q", "-U"]),
    FlagSpec::short_only(
        "-Rns",
        "Remove packages, configs, and unneeded dependencies",
    )
    .common()
    .conflicts_with(&["-S", "-Syu", "-Q", "-U"]),
    FlagSpec::short_only("-Q", "Query installed package database").common(),
    FlagSpec::short_only("-Qe", "List explicitly installed packages"),
    FlagSpec::short_only("-Qm", "List foreign (AUR) packages"),
    FlagSpec::short_only("-Qs", "Search installed packages").common(),
    FlagSpec::short_only("-Qi", "Display info for an installed package"),
    FlagSpec::short_only("-Ql", "List files owned by an installed package"),
    FlagSpec::with_value(
        Some("-Qo"),
        None,
        FILE_ARG_REQ,
        "Query which package owns a file",
    ),
    FlagSpec::with_value(
        Some("-U"),
        None,
        FILE_ARG_REQ,
        "Install or upgrade a local package archive",
    ),
    FlagSpec::long_only("--noconfirm", "Bypass all confirmation prompts").common(),
    FlagSpec::long_only("--needed", "Do not reinstall up-to-date targets").common(),
    FlagSpec::with_value(
        None,
        Some("--color"),
        ArgSpec::required(
            "when",
            "Colorize output",
            ValueSource::Enum(COLOR_AUTO_ENUM),
        ),
        "Specify when to enable coloring",
    ),
    FlagSpec::with_value(
        None,
        Some("--overwrite"),
        ArgSpec::required(
            "glob",
            "Conflicting file glob to overwrite",
            ValueSource::Freeform,
        ),
        "Overwrite conflicting files matching glob",
    ),
    FlagSpec::long_only("--asdeps", "Mark packages as installed as dependencies"),
    FlagSpec::long_only("--asexplicit", "Mark packages as explicitly installed"),
];

const AUR_HELPER_FLAGS: &[FlagSpec] = &[
    FlagSpec::short_only("-S", "Install packages from repos or AUR").common(),
    FlagSpec::short_only("-Syu", "Full repo and AUR system upgrade").common(),
    FlagSpec::short_only("-Sua", "Upgrade AUR packages only"),
    FlagSpec::short_only("-Ss", "Search repos and AUR").common(),
    FlagSpec::short_only("-Si", "Show package info from repos or AUR"),
    FlagSpec::short_only("-Rns", "Remove packages and unneeded dependencies").common(),
    FlagSpec::short_only("-Q", "Query installed packages"),
    FlagSpec::short_only("-Qs", "Search installed packages"),
    FlagSpec::short_only("-Qi", "Show installed package info"),
    FlagSpec::short_only("-Yc", "Remove unneeded dependencies"),
    FlagSpec::long_only("--aur", "Operate only on AUR targets"),
    FlagSpec::long_only("--repo", "Operate only on sync repository targets"),
    FlagSpec::long_only("--noconfirm", "Bypass confirmation prompts").common(),
    FlagSpec::long_only("--needed", "Skip up-to-date packages").common(),
    FlagSpec::long_only("--cleanafter", "Remove build files after install"),
    FlagSpec::with_value(
        None,
        Some("--color"),
        ArgSpec::required(
            "when",
            "Colorize output",
            ValueSource::Enum(COLOR_AUTO_ENUM),
        ),
        "Specify when to enable coloring",
    ),
];

const MAKEPKG_FLAGS: &[FlagSpec] = &[
    FlagSpec::short_only("-si", "Sync dependencies and install built package").common(),
    FlagSpec::bool_flag(
        Some("-s"),
        Some("--syncdeps"),
        "Install missing dependencies with pacman",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-i"),
        Some("--install"),
        "Install package after successful build",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-r"),
        Some("--rmdeps"),
        "Remove installed build dependencies after build",
    ),
    FlagSpec::bool_flag(
        Some("-c"),
        Some("--clean"),
        "Clean up work files after build",
    ),
    FlagSpec::bool_flag(
        Some("-C"),
        Some("--cleanbuild"),
        "Remove $srcdir before building",
    ),
    FlagSpec::bool_flag(
        Some("-f"),
        Some("--force"),
        "Overwrite existing built package",
    ),
    FlagSpec::with_value(
        Some("-p"),
        None,
        FILE_ARG_REQ,
        "Use an alternate build script",
    ),
    FlagSpec::long_only("--noconfirm", "Do not ask for confirmation"),
    FlagSpec::long_only("--skipinteg", "Skip source integrity verification"),
    FlagSpec::long_only("--printsrcinfo", "Generate and print .SRCINFO"),
];

// ---------------------------------------------------------------------------
// RPM Family (`dnf`, `yum`, `rpm`)
// ---------------------------------------------------------------------------

const DNF_COMMON_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-y"),
        Some("--assumeyes"),
        "Automatically answer yes for all questions",
    )
    .common(),
    FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Quiet operation"),
    FlagSpec::long_only("--refresh", "Force refreshing metadata before running"),
    FlagSpec::with_value(
        None,
        Some("--enablerepo"),
        ArgSpec::required("repo", "Repository ID or glob", ValueSource::Freeform),
        "Enable additional repositories",
    )
    .repeatable(),
    FlagSpec::with_value(
        None,
        Some("--disablerepo"),
        ArgSpec::required("repo", "Repository ID or glob", ValueSource::Freeform),
        "Disable specified repositories",
    )
    .repeatable(),
    FlagSpec::long_only(
        "--allowerasing",
        "Allow erasing installed packages to resolve dependencies",
    ),
];

const DNF_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install packages",
        DNF_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove packages",
        DNF_COMMON_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "upgrade",
        "Upgrade packages to latest versions",
        DNF_COMMON_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "update",
        "Alias for upgrade",
        DNF_COMMON_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "search",
        "Search package details for keywords",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "info",
        "Display package details and summary",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args("list", "List packages by status", &[], &[QUERY_ARG_OPT]),
    SubcommandSpec::simple(
        "autoremove",
        "Remove unneeded leaf packages",
        DNF_COMMON_FLAGS,
    ),
    SubcommandSpec::with_args(
        "clean",
        "Remove cached data",
        &[],
        &[ArgSpec::required(
            "target",
            "Cache category to clear",
            ValueSource::Enum(&[
                EnumValue::new("all", "Remove all cached files"),
                EnumValue::new("metadata", "Remove repository metadata"),
                EnumValue::new("packages", "Remove cached package files"),
                EnumValue::new("dbcache", "Remove SQLite cache files"),
            ]),
        )],
    ),
    SubcommandSpec::simple("history", "Display or use transaction history", &[]),
    SubcommandSpec::simple("repolist", "Display configured software repositories", &[]),
    SubcommandSpec::with_args(
        "provides",
        "Find which package provides a file or capability",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::simple("check-update", "Check for available package upgrades", &[]),
    SubcommandSpec::simple("makecache", "Generate the metadata cache", &[]),
];

const RPM_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-ivh"),
        None,
        RPM_ARG_REQ,
        "Install RPM with verbose progress hash marks",
    )
    .common(),
    FlagSpec::with_value(
        Some("-Uvh"),
        None,
        RPM_ARG_REQ,
        "Upgrade or install RPM with progress",
    )
    .common(),
    FlagSpec::with_value(
        Some("-i"),
        Some("--install"),
        RPM_ARG_REQ,
        "Install an RPM package",
    ),
    FlagSpec::with_value(
        Some("-U"),
        Some("--upgrade"),
        RPM_ARG_REQ,
        "Upgrade or install an RPM package",
    ),
    FlagSpec::with_value(
        Some("-e"),
        Some("--erase"),
        PKG_ARG_REQ,
        "Erase (uninstall) packages",
    ),
    FlagSpec::short_only("-qa", "Query all installed packages").common(),
    FlagSpec::with_value(
        Some("-qi"),
        None,
        PKG_ARG_REQ,
        "Display info for an installed package",
    ),
    FlagSpec::with_value(
        Some("-ql"),
        None,
        PKG_ARG_REQ,
        "List files owned by a package",
    ),
    FlagSpec::with_value(
        Some("-qf"),
        None,
        FILE_ARG_REQ,
        "Query package owning a file",
    ),
    FlagSpec::long_only("--nodeps", "Do not verify package dependencies"),
    FlagSpec::long_only("--force", "Force installation replacing files or packages"),
];

// ---------------------------------------------------------------------------
// Alpine (`apk`), SUSE (`zypper`), Nix (`nix`, `nixos-rebuild`)
// ---------------------------------------------------------------------------

const APK_FLAGS: &[FlagSpec] = &[
    FlagSpec::long_only("--no-cache", "Do not cache repository index locally").common(),
    FlagSpec::bool_flag(
        Some("-U"),
        Some("--update-cache"),
        "Update repository cache before action",
    ),
    FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Print less information"),
    FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Print detailed output"),
    FlagSpec::with_value(
        Some("-t"),
        Some("--virtual"),
        ArgSpec::required("name", "Virtual package group name", ValueSource::Freeform),
        "Create a virtual package with specified dependencies",
    ),
];

const APK_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args("add", "Install packages", APK_FLAGS, &[PKG_ARG_REQ]),
    SubcommandSpec::with_args("del", "Delete packages", APK_FLAGS, &[PKG_ARG_REQ]),
    SubcommandSpec::simple("update", "Update repository indexes", APK_FLAGS),
    SubcommandSpec::simple("upgrade", "Upgrade installed packages", APK_FLAGS),
    SubcommandSpec::with_args(
        "search",
        "Search package names and descriptions",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "info",
        "Show detailed package information",
        &[],
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "list",
        "List packages matching pattern",
        &[],
        &[QUERY_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "fix",
        "Repair or reinstall packages",
        APK_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::simple("cache", "Manage local package cache", &[]),
    SubcommandSpec::simple("version", "Compare package versions", &[]),
];

const ZYPPER_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-n"),
        Some("--non-interactive"),
        "Do not ask interactive questions",
    )
    .common(),
    FlagSpec::bool_flag(Some("-y"), None, "Automatically confirm prompts").common(),
    FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Increase verbosity"),
    FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Suppress normal output"),
    FlagSpec::long_only("--no-confirm", "Skip confirmation prompts"),
];

const ZYPPER_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args("install", "Install packages", ZYPPER_FLAGS, &[PKG_ARG_REQ])
        .with_aliases(&["in"]),
    SubcommandSpec::with_args("remove", "Remove packages", ZYPPER_FLAGS, &[PKG_ARG_REQ])
        .with_aliases(&["rm"]),
    SubcommandSpec::with_args(
        "update",
        "Update installed packages",
        ZYPPER_FLAGS,
        &[PKG_ARG_OPT],
    )
    .with_aliases(&["up"]),
    SubcommandSpec::simple("dup", "Perform distribution upgrade", ZYPPER_FLAGS),
    SubcommandSpec::simple("refresh", "Refresh all repositories", ZYPPER_FLAGS)
        .with_aliases(&["ref"]),
    SubcommandSpec::with_args("search", "Search for packages", &[], &[QUERY_ARG_REQ])
        .with_aliases(&["se"]),
    SubcommandSpec::with_args("info", "Show full package information", &[], &[PKG_ARG_REQ])
        .with_aliases(&["if"]),
    SubcommandSpec::simple("repos", "List all defined repositories", &[]).with_aliases(&["lr"]),
    SubcommandSpec::simple("clean", "Clean local caches", &[]),
    SubcommandSpec::simple("patch", "Install needed patches", ZYPPER_FLAGS),
];

const NIX_FLAKE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("update", "Update flake lock file", &[]),
    SubcommandSpec::simple(
        "check",
        "Check whether flake evaluates and checks pass",
        &[],
    ),
    SubcommandSpec::simple("show", "Show outputs provided by a flake", &[]),
    SubcommandSpec::simple(
        "init",
        "Create a flake in the current directory from a template",
        &[],
    ),
    SubcommandSpec::simple("new", "Create a new directory from a flake template", &[]),
    SubcommandSpec::simple("lock", "Create or update flake.lock", &[]),
    SubcommandSpec::simple("metadata", "Show flake metadata", &[]),
];

const NIX_PROFILE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install a package into profile",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove packages from profile",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple("list", "List installed profile packages", &[]),
    SubcommandSpec::with_args("upgrade", "Upgrade profile packages", &[], &[PKG_ARG_OPT]),
];

const NIX_STORE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("gc", "Perform garbage collection on Nix store", &[]),
    SubcommandSpec::simple("optimise", "Replace identical files with hard links", &[]),
    SubcommandSpec::simple("verify", "Verify integrity of Nix store", &[]),
    SubcommandSpec::simple(
        "diff-closures",
        "Show closure differences between two store paths",
        &[],
    ),
];

const NIX_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-L"),
        Some("--print-build-logs"),
        "Print full build logs",
    )
    .common(),
    FlagSpec::long_only("--impure", "Allow access to mutable paths and environment"),
    FlagSpec::long_only(
        "--refresh",
        "Consider all previously downloaded files out-of-date",
    ),
    FlagSpec::with_value(
        None,
        Some("--extra-experimental-features"),
        ArgSpec::required(
            "features",
            "Space-separated experimental features",
            ValueSource::Freeform,
        ),
        "Enable extra Nix experimental features",
    ),
];

const NIX_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "develop",
        "Run a bash shell providing build environment",
        NIX_FLAGS,
    ),
    SubcommandSpec::simple(
        "build",
        "Build a derivation or fetch a store path",
        NIX_FLAGS,
    ),
    SubcommandSpec::simple("run", "Run a Nix application", NIX_FLAGS),
    SubcommandSpec::with_args(
        "shell",
        "Run a shell with specified packages available",
        NIX_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_nested(
        "flake",
        "Manage Nix flakes",
        NIX_FLAGS,
        NIX_FLAKE_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "search",
        "Search nixpkgs for packages",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_nested(
        "profile",
        "Manage Nix user profiles",
        &[],
        NIX_PROFILE_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "store",
        "Inspect or optimize the Nix store",
        &[],
        NIX_STORE_SUBCOMMANDS,
    ),
    SubcommandSpec::simple("eval", "Evaluate a Nix expression", NIX_FLAGS),
    SubcommandSpec::simple("fmt", "Reformat your code in the standard style", &[]),
    SubcommandSpec::simple("log", "Show build log of a derivation", &[]),
];

const NIXOS_REBUILD_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        None,
        Some("--flake"),
        ArgSpec::required(
            "flake-uri",
            "Flake URI (e.g. .#hostname)",
            ValueSource::Freeform,
        ),
        "Build NixOS configuration from a flake",
    )
    .common(),
    FlagSpec::long_only("--upgrade", "Update root channel before building"),
    FlagSpec::long_only("--rollback", "Roll back to previous configuration"),
    FlagSpec::long_only("--show-trace", "Show detailed Nix evaluation stack trace"),
    FlagSpec::long_only("--impure", "Allow impure evaluation"),
    FlagSpec::with_value(
        None,
        Some("--target-host"),
        ArgSpec::required("host", "Remote SSH target host", ValueSource::Freeform),
        "Deploy configuration to a remote host",
    ),
    FlagSpec::long_only("--use-remote-sudo", "Use sudo on the remote target host"),
];

const NIXOS_REBUILD_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "switch",
        "Build, activate, and make configuration boot default",
        NIXOS_REBUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "boot",
        "Build and make boot default without activating now",
        NIXOS_REBUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "test",
        "Build and activate without adding boot entry",
        NIXOS_REBUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "build",
        "Build configuration without activating",
        NIXOS_REBUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "dry-build",
        "Show what would be built or downloaded",
        NIXOS_REBUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "dry-activate",
        "Show what activation would change",
        NIXOS_REBUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "build-vm",
        "Build a script to run configuration in a QEMU VM",
        NIXOS_REBUILD_FLAGS,
    ),
];

// ---------------------------------------------------------------------------
// macOS / Homebrew (`brew`, `open`, `pbcopy`, `pbpaste`, `launchctl`, `defaults`, `xcode-select`)
// ---------------------------------------------------------------------------

const BREW_FLAGS: &[FlagSpec] = &[
    FlagSpec::long_only("--cask", "Treat all named arguments as casks").common(),
    FlagSpec::long_only("--formula", "Treat all named arguments as formulae"),
    FlagSpec::long_only("--greedy", "Also include casks with auto_updates true"),
    FlagSpec::bool_flag(
        Some("-n"),
        Some("--dry-run"),
        "Show what would be done without doing it",
    ),
    FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Print extra output"),
];

const BREW_SERVICES_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List all managed background services", &[]),
    SubcommandSpec::with_args(
        "start",
        "Start a service immediately and at login",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "stop",
        "Stop a service immediately and unregister",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args("restart", "Restart a service", &[], &[PKG_ARG_REQ]),
    SubcommandSpec::with_args(
        "info",
        "Show detailed service information",
        &[],
        &[PKG_ARG_REQ],
    ),
];

const BREW_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install a formula or cask",
        BREW_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall a formula or cask",
        BREW_FLAGS,
        &[PKG_ARG_REQ],
    )
    .with_aliases(&["rm", "remove"]),
    SubcommandSpec::with_args(
        "upgrade",
        "Upgrade outdated formulae and casks",
        BREW_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::simple(
        "update",
        "Fetch newest version of Homebrew and formulae",
        &[],
    ),
    SubcommandSpec::with_args(
        "search",
        "Search available formulae and casks",
        BREW_FLAGS,
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "info",
        "Display brief statistics and info for packages",
        BREW_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::simple("list", "List all installed formulae and casks", BREW_FLAGS),
    SubcommandSpec::simple(
        "outdated",
        "List installed packages with newer versions available",
        BREW_FLAGS,
    ),
    SubcommandSpec::simple(
        "cleanup",
        "Remove stale lock files and outdated downloads",
        BREW_FLAGS,
    ),
    SubcommandSpec::simple(
        "doctor",
        "Check system for potential Homebrew problems",
        &[],
    ),
    SubcommandSpec::with_nested(
        "services",
        "Manage background services via launchd/systemd",
        &[],
        BREW_SERVICES_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args("tap", "Tap a formula repository", &[], &[QUERY_ARG_OPT]),
    SubcommandSpec::with_args("untap", "Remove a tapped repository", &[], &[QUERY_ARG_REQ]),
    SubcommandSpec::with_args(
        "deps",
        "Show dependencies for formulae",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple(
        "leaves",
        "List installed formulae not required by others",
        &[],
    ),
    SubcommandSpec::simple("autoremove", "Uninstall unneeded dependency formulae", &[]),
];

const OPEN_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-a"),
        None,
        ArgSpec::required(
            "application",
            "Application name to open with",
            ValueSource::Freeform,
        ),
        "Specify application used to open file",
    )
    .common(),
    FlagSpec::with_value(
        Some("-b"),
        None,
        ArgSpec::required("bundle-id", "Bundle identifier", ValueSource::Freeform),
        "Specify bundle identifier for application",
    ),
    FlagSpec::short_only("-R", "Reveal file(s) in Finder instead of opening").common(),
    FlagSpec::short_only("-e", "Open file with TextEdit"),
    FlagSpec::short_only("-t", "Open file with default text editor"),
    FlagSpec::short_only("-n", "Open a new instance of the application"),
    FlagSpec::short_only("-W", "Wait until applications exit"),
];

const LAUNCHCTL_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List loaded launchd jobs", &[]),
    SubcommandSpec::with_args(
        "bootstrap",
        "Bootstrap a service into a domain",
        &[],
        &[
            ArgSpec::required(
                "domain",
                "Target domain (e.g. gui/501, system)",
                ValueSource::Freeform,
            ),
            FILE_ARG_REQ,
        ],
    ),
    SubcommandSpec::with_args(
        "bootout",
        "Tear down a service from a domain",
        &[],
        &[ArgSpec::required(
            "service-target",
            "Domain or service target",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "kickstart",
        "Force an existing service to start",
        &[FlagSpec::short_only("-k", "Kill running instance before starting").common()],
        &[ArgSpec::required(
            "service-target",
            "Service target",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "enable",
        "Enable a service",
        &[],
        &[ArgSpec::required(
            "service-target",
            "Service target",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "disable",
        "Disable a service",
        &[],
        &[ArgSpec::required(
            "service-target",
            "Service target",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "print",
        "Print information about a domain or service",
        &[],
        &[ArgSpec::required(
            "target",
            "Domain or service target",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "load",
        "Load launchd plist (legacy)",
        &[FlagSpec::short_only("-w", "Override Disabled key")],
        &[FILE_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "unload",
        "Unload launchd plist (legacy)",
        &[FlagSpec::short_only("-w", "Write Disabled key")],
        &[FILE_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "start",
        "Start a job by label",
        &[],
        &[ArgSpec::required(
            "label",
            "Service label",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "stop",
        "Stop a job by label",
        &[],
        &[ArgSpec::required(
            "label",
            "Service label",
            ValueSource::Freeform,
        )],
    ),
];

const DEFAULTS_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "read",
        "Read user defaults for a domain or key",
        &[],
        &[
            ArgSpec::optional(
                "domain",
                "Preference domain (e.g. com.apple.dock)",
                ValueSource::Freeform,
            ),
            ArgSpec::optional("key", "Preference key", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "write",
        "Write a user default value",
        &[],
        &[
            ArgSpec::required("domain", "Preference domain", ValueSource::Freeform),
            ArgSpec::required("key", "Preference key", ValueSource::Freeform),
            ArgSpec::required("value", "Value to write", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "delete",
        "Delete a domain or key",
        &[],
        &[
            ArgSpec::required("domain", "Preference domain", ValueSource::Freeform),
            ArgSpec::optional("key", "Preference key", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::simple("domains", "List all preference domains", &[]),
    SubcommandSpec::with_args(
        "find",
        "Search all defaults for a word",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "export",
        "Export domain to plist file",
        &[],
        &[
            ArgSpec::required("domain", "Domain", ValueSource::Freeform),
            FILE_ARG_REQ,
        ],
    ),
    SubcommandSpec::with_args(
        "import",
        "Import domain from plist file",
        &[],
        &[
            ArgSpec::required("domain", "Domain", ValueSource::Freeform),
            FILE_ARG_REQ,
        ],
    ),
];

const XCODE_SELECT_FLAGS: &[FlagSpec] = &[
    FlagSpec::long_only("--install", "Install Xcode Command Line Tools").common(),
    FlagSpec::bool_flag(
        Some("-p"),
        Some("--print-path"),
        "Print path of active developer directory",
    )
    .common(),
    FlagSpec::with_value(
        Some("-s"),
        Some("--switch"),
        DIR_ARG_REQ,
        "Set active developer directory",
    ),
    FlagSpec::bool_flag(
        Some("-r"),
        Some("--reset"),
        "Reset to default developer directory",
    ),
    FlagSpec::bool_flag(Some("-v"), Some("--version"), "Print xcode-select version"),
];

// ---------------------------------------------------------------------------
// Windows (`winget`, `choco`, `scoop`, `wsl`, `netsh`, `tasklist`, `taskkill`, `icacls`)
// ---------------------------------------------------------------------------

const WINGET_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        None,
        Some("--id"),
        ArgSpec::required("id", "Exact package identifier", ValueSource::Freeform),
        "Filter results by exact package ID",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-e"),
        Some("--exact"),
        "Match package query with exact case",
    )
    .common(),
    FlagSpec::bool_flag(Some("-h"), Some("--silent"), "Run installer in silent mode").common(),
    FlagSpec::long_only("--all", "Upgrade all available packages"),
    FlagSpec::long_only(
        "--accept-package-agreements",
        "Accept all package license agreements",
    ),
    FlagSpec::long_only("--accept-source-agreements", "Accept all source agreements"),
    FlagSpec::with_value(
        Some("-s"),
        Some("--source"),
        ArgSpec::required(
            "source",
            "Package source name",
            ValueSource::Enum(WINGET_SOURCE_ENUM),
        ),
        "Restrict search to specified source",
    ),
];

const WINGET_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install the given package",
        WINGET_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall the given package",
        WINGET_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "upgrade",
        "Upgrade installed packages",
        WINGET_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "search",
        "Find and show basic info of packages",
        WINGET_FLAGS,
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "list",
        "Display installed packages",
        WINGET_FLAGS,
        &[QUERY_ARG_OPT],
    ),
    SubcommandSpec::with_args(
        "show",
        "Show detailed metadata for a package",
        WINGET_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple("source", "Manage package sources", &[]),
    SubcommandSpec::with_args(
        "export",
        "Export installed packages to JSON",
        &[],
        &[FILE_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "import",
        "Install packages listed in JSON file",
        &[],
        &[FILE_ARG_REQ],
    ),
    SubcommandSpec::simple("pin", "Manage package version pins", &[]),
    SubcommandSpec::simple("settings", "Open winget settings", &[]),
];

const CHOCO_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-y"),
        Some("--yes"),
        "Confirm all prompts automatically",
    )
    .common(),
    FlagSpec::long_only("--pre", "Include prerelease packages"),
    FlagSpec::bool_flag(Some("-f"), Some("--force"), "Force package operation"),
    FlagSpec::with_value(
        None,
        Some("--version"),
        ArgSpec::required("version", "Specific package version", ValueSource::Freeform),
        "Target a specific package version",
    ),
    FlagSpec::with_value(
        Some("-s"),
        Some("--source"),
        ArgSpec::required("source", "Package feed URL or name", ValueSource::Freeform),
        "Specify package source",
    ),
];

const CHOCO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install packages from feeds",
        CHOCO_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall packages",
        CHOCO_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "upgrade",
        "Upgrade installed packages (or 'all')",
        CHOCO_FLAGS,
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "search",
        "Search remote or local packages",
        &[],
        &[QUERY_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "list",
        "List locally installed packages",
        &[],
        &[QUERY_ARG_OPT],
    ),
    SubcommandSpec::with_args("info", "Retrieve package information", &[], &[PKG_ARG_REQ]),
    SubcommandSpec::simple("outdated", "List outdated packages", &[]),
    SubcommandSpec::simple("pin", "Suppress upgrades for a package", &[]),
    SubcommandSpec::simple("source", "View and configure default sources", &[]),
    SubcommandSpec::simple("config", "Retrieve and configure config settings", &[]),
    SubcommandSpec::simple("feature", "View and configure choco features", &[]),
];

const SCOOP_BUCKET_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "add",
        "Add a Scoop bucket",
        &[],
        &[ArgSpec::required(
            "bucket",
            "Bucket name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("list", "List added buckets", &[]),
    SubcommandSpec::with_args(
        "rm",
        "Remove a Scoop bucket",
        &[],
        &[ArgSpec::required(
            "bucket",
            "Bucket name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("known", "List known official buckets", &[]),
];

const SCOOP_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-g"),
        Some("--global"),
        "Operate on globally installed apps",
    ),
    FlagSpec::bool_flag(Some("-a"), Some("--all"), "Operate on all apps"),
    FlagSpec::bool_flag(Some("-k"), Some("--no-cache"), "Do not use download cache"),
];

const SCOOP_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args("install", "Install apps", SCOOP_FLAGS, &[PKG_ARG_REQ]),
    SubcommandSpec::with_args("uninstall", "Uninstall apps", SCOOP_FLAGS, &[PKG_ARG_REQ]),
    SubcommandSpec::with_args(
        "update",
        "Update Scoop and installed apps",
        SCOOP_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::with_args("search", "Search available apps", &[], &[QUERY_ARG_REQ]),
    SubcommandSpec::with_args("list", "List installed apps", &[], &[QUERY_ARG_OPT]),
    SubcommandSpec::with_args(
        "info",
        "Display information about an app",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::simple("status", "Show status and check for new app versions", &[]),
    SubcommandSpec::with_nested(
        "bucket",
        "Manage Scoop buckets",
        &[],
        SCOOP_BUCKET_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "cleanup",
        "Remove old app versions",
        SCOOP_FLAGS,
        &[PKG_ARG_OPT],
    ),
    SubcommandSpec::simple("cache", "Show or clear download cache", &[]),
    SubcommandSpec::simple("checkup", "Check for potential system issues", &[]),
    SubcommandSpec::with_args(
        "which",
        "Locate a shim or executable",
        &[],
        &[ArgSpec::required(
            "command",
            "Command name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "hold",
        "Hold an app to disable updates",
        &[],
        &[PKG_ARG_REQ],
    ),
    SubcommandSpec::with_args(
        "unhold",
        "Unhold an app to enable updates",
        &[],
        &[PKG_ARG_REQ],
    ),
];

const WSL_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-l"),
        Some("--list"),
        "List installed Linux distributions",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-v"),
        Some("--verbose"),
        "Show detailed distribution state and version",
    )
    .common(),
    FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Only show distribution names"),
    FlagSpec::long_only("--online", "List available distributions for installation"),
    FlagSpec::with_value(
        Some("-d"),
        Some("--distribution"),
        ArgSpec::required("distro", "WSL distribution name", ValueSource::Freeform),
        "Run the specified Linux distribution",
    )
    .common(),
    FlagSpec::with_value(
        Some("-u"),
        Some("--user"),
        ArgSpec::required("user", "Linux username", ValueSource::Freeform),
        "Run as the specified Linux user",
    ),
    FlagSpec::with_value(None, Some("--cd"), DIR_ARG_REQ, "Set starting directory"),
    FlagSpec::long_only("--install", "Install WSL and default Linux distribution"),
    FlagSpec::long_only("--update", "Update the WSL kernel"),
    FlagSpec::long_only(
        "--shutdown",
        "Immediately terminate all running distributions and WSL2 VM",
    )
    .common(),
    FlagSpec::with_value(
        Some("-t"),
        Some("--terminate"),
        ArgSpec::required("distro", "Distribution to stop", ValueSource::Freeform),
        "Terminate the specified distribution",
    ),
    FlagSpec::with_value(
        None,
        Some("--set-default"),
        ArgSpec::required("distro", "Default distribution name", ValueSource::Freeform),
        "Set the default WSL distribution",
    ),
    FlagSpec::with_value(
        None,
        Some("--set-default-version"),
        ArgSpec::required(
            "version",
            "WSL version",
            ValueSource::Enum(WSL_VERSION_ENUM),
        ),
        "Change default WSL install version (1 or 2)",
    ),
    FlagSpec::long_only("--status", "Show WSL configuration status"),
    FlagSpec::bool_flag(
        Some("-e"),
        Some("--exec"),
        "Execute command without default Linux shell",
    ),
];

const NETSH_INTERFACE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("ipv4", "Configure IPv4 interface settings", &[]),
    SubcommandSpec::simple("ipv6", "Configure IPv6 interface settings", &[]),
    SubcommandSpec::simple("portproxy", "Manage IPv4/IPv6 port forwarding proxies", &[]),
    SubcommandSpec::simple("show", "Show network interfaces", &[]),
];

const NETSH_WLAN_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "show",
        "Display wireless profiles, interfaces, and networks",
        &[],
    ),
    SubcommandSpec::simple("connect", "Connect to a wireless network", &[]),
    SubcommandSpec::simple("disconnect", "Disconnect from a wireless network", &[]),
    SubcommandSpec::simple("export", "Export wireless profile to XML", &[]),
];

const NETSH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_nested(
        "interface",
        "Configure network interfaces and portproxy",
        &[],
        NETSH_INTERFACE_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "wlan",
        "Manage wireless LAN settings",
        &[],
        NETSH_WLAN_SUBCOMMANDS,
    ),
    SubcommandSpec::simple("advfirewall", "Configure Windows Defender Firewall", &[]),
    SubcommandSpec::simple("winhttp", "Manage WinHTTP proxy settings", &[]),
    SubcommandSpec::simple("winsock", "Inspect or reset Winsock catalog", &[]),
];

const TASKLIST_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("/FO"),
        None,
        ArgSpec::required(
            "format",
            "Output format",
            ValueSource::Enum(TASKLIST_FORMAT_ENUM),
        ),
        "Specify output format (TABLE, LIST, CSV)",
    )
    .common(),
    FlagSpec::with_value(
        Some("/FI"),
        None,
        ArgSpec::required(
            "filter",
            "Filter expression (e.g. IMAGENAME eq node.exe)",
            ValueSource::Freeform,
        ),
        "Filter displayed tasks",
    )
    .common()
    .repeatable(),
    FlagSpec::short_only("/SVC", "Display services hosted in each process").common(),
    FlagSpec::short_only("/V", "Display verbose task information"),
    FlagSpec::short_only("/M", "List loaded DLL modules"),
    FlagSpec::short_only("/NH", "Omit column headers in output"),
];

const TASKKILL_FLAGS: &[FlagSpec] = &[
    FlagSpec::short_only("/F", "Forcefully terminate process(es)").common(),
    FlagSpec::with_value(
        Some("/IM"),
        None,
        ArgSpec::required(
            "image-name",
            "Executable image name (e.g. node.exe)",
            ValueSource::Freeform,
        ),
        "Specify image name of process to terminate",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("/PID"),
        None,
        ArgSpec::required("pid", "Process ID", ValueSource::Freeform),
        "Specify PID of process to terminate",
    )
    .common()
    .repeatable(),
    FlagSpec::short_only("/T", "Terminate process and any child processes").common(),
    FlagSpec::with_value(
        Some("/FI"),
        None,
        ArgSpec::required("filter", "Filter expression", ValueSource::Freeform),
        "Select set of tasks using a filter",
    )
    .repeatable(),
];

const ICACLS_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("/grant"),
        None,
        ArgSpec::required(
            "user:perm",
            "Principal and permission mask",
            ValueSource::Freeform,
        ),
        "Grant specified user access rights",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("/deny"),
        None,
        ArgSpec::required(
            "user:perm",
            "Principal and permission mask",
            ValueSource::Freeform,
        ),
        "Explicitly deny user access rights",
    )
    .repeatable(),
    FlagSpec::with_value(
        Some("/remove"),
        None,
        ArgSpec::required("user", "Principal name", ValueSource::Freeform),
        "Remove all occurrences of user SID in ACL",
    ),
    FlagSpec::short_only("/T", "Traverse all matching files/directories recursively").common(),
    FlagSpec::short_only("/C", "Continue on file errors"),
    FlagSpec::short_only("/Q", "Suppress success messages"),
    FlagSpec::short_only("/reset", "Replace ACLs with default inherited ACLs"),
    FlagSpec::short_only("/inheritance:e", "Enable ACL inheritance"),
    FlagSpec::short_only("/inheritance:d", "Disable inheritance and copy ACEs"),
    FlagSpec::short_only("/inheritance:r", "Remove all inherited ACEs"),
];

// ---------------------------------------------------------------------------
// Exported Platform Package & Native Utility Catalog
// ---------------------------------------------------------------------------

pub static SPECS: &[CommandSpec] = &[
    // Debian / Ubuntu family
    CommandSpec::new("apt", "Debian/Ubuntu interactive package manager")
        .with_platform(PlatformFilter::DEBIAN_FAMILY)
        .with_flags(APT_COMMON_FLAGS)
        .with_subcommands(APT_SUBCOMMANDS),
    CommandSpec::new("apt-get", "Debian/Ubuntu APT package handling utility")
        .with_platform(PlatformFilter::DEBIAN_FAMILY)
        .with_flags(APT_COMMON_FLAGS)
        .with_subcommands(APT_GET_SUBCOMMANDS),
    CommandSpec::new("apt-cache", "Query the Debian/Ubuntu APT package cache")
        .with_platform(PlatformFilter::DEBIAN_FAMILY)
        .with_subcommands(APT_CACHE_SUBCOMMANDS),
    CommandSpec::new("dpkg", "Low-level Debian package manager")
        .with_platform(PlatformFilter::DEBIAN_FAMILY)
        .with_flags(DPKG_FLAGS)
        .with_args(&[PKG_ARG_OPT]),
    // Arch Linux family
    CommandSpec::new("pacman", "Arch Linux package manager")
        .with_platform(PlatformFilter::ARCH_FAMILY)
        .with_flags(PACMAN_FLAGS)
        .with_args(&[PKG_ARG_OPT]),
    CommandSpec::new("yay", "Yet another Yogurt — Arch AUR helper")
        .with_platform(PlatformFilter::ARCH_FAMILY)
        .with_flags(AUR_HELPER_FLAGS)
        .with_args(&[PKG_ARG_OPT]),
    CommandSpec::new("paru", "Feature-packed Arch Linux AUR helper")
        .with_platform(PlatformFilter::ARCH_FAMILY)
        .with_flags(AUR_HELPER_FLAGS)
        .with_args(&[PKG_ARG_OPT]),
    CommandSpec::new("makepkg", "Build Arch Linux packages from PKGBUILD")
        .with_platform(PlatformFilter::ARCH_FAMILY)
        .with_flags(MAKEPKG_FLAGS),
    // RPM family (Fedora / RHEL / Rocky / Alma / CentOS)
    CommandSpec::new("dnf", "Fedora/RHEL next-generation RPM package manager")
        .with_platform(PlatformFilter::RPM_FAMILY)
        .with_flags(DNF_COMMON_FLAGS)
        .with_subcommands(DNF_SUBCOMMANDS),
    CommandSpec::new("yum", "RHEL/CentOS RPM package manager")
        .with_platform(PlatformFilter::RPM_FAMILY)
        .with_flags(DNF_COMMON_FLAGS)
        .with_subcommands(DNF_SUBCOMMANDS),
    CommandSpec::new("rpm", "Low-level RPM package manager")
        .with_platform(PlatformFilter::RPM_FAMILY)
        .with_flags(RPM_FLAGS)
        .with_args(&[PKG_ARG_OPT]),
    // Alpine
    CommandSpec::new("apk", "Alpine Linux package keeper")
        .with_platform(PlatformFilter::ALPINE)
        .with_flags(APK_FLAGS)
        .with_subcommands(APK_SUBCOMMANDS),
    // openSUSE / SLES
    CommandSpec::new("zypper", "openSUSE/SLES command-line package manager")
        .with_platform(PlatformFilter::SUSE)
        .with_flags(ZYPPER_FLAGS)
        .with_subcommands(ZYPPER_SUBCOMMANDS),
    // Nix / NixOS
    CommandSpec::new("nix", "Nix purely functional package manager")
        .with_platform(PlatformFilter::LINUX_OR_MACOS)
        .with_flags(NIX_FLAGS)
        .with_subcommands(NIX_SUBCOMMANDS),
    CommandSpec::new("nixos-rebuild", "Reconfigure a NixOS machine")
        .with_platform(PlatformFilter::NIXOS)
        .with_flags(NIXOS_REBUILD_FLAGS)
        .with_subcommands(NIXOS_REBUILD_SUBCOMMANDS),
    // macOS / Homebrew
    CommandSpec::new("brew", "Homebrew package manager for macOS and Linux")
        .with_platform(PlatformFilter::LINUX_OR_MACOS)
        .with_flags(BREW_FLAGS)
        .with_subcommands(BREW_SUBCOMMANDS),
    CommandSpec::new("open", "Open files, folders, and URLs on macOS")
        .with_platform(PlatformFilter::MACOS)
        .with_flags(OPEN_FLAGS)
        .with_args(&[PATH_ARG_REQ]),
    CommandSpec::new("pbcopy", "Copy standard input to the macOS clipboard")
        .with_platform(PlatformFilter::MACOS)
        .with_flags(&[FlagSpec::with_value(
            Some("-pboard"),
            None,
            ArgSpec::required(
                "pasteboard",
                "Target pasteboard",
                ValueSource::Enum(PBOARD_ENUM),
            ),
            "Specify pasteboard to copy to",
        )]),
    CommandSpec::new(
        "pbpaste",
        "Write macOS clipboard contents to standard output",
    )
    .with_platform(PlatformFilter::MACOS)
    .with_flags(&[
        FlagSpec::with_value(
            Some("-pboard"),
            None,
            ArgSpec::required(
                "pasteboard",
                "Source pasteboard",
                ValueSource::Enum(PBOARD_ENUM),
            ),
            "Specify pasteboard to read from",
        ),
        FlagSpec::with_value(
            Some("-Prefer"),
            None,
            ArgSpec::required(
                "type",
                "Preferred clipboard format",
                ValueSource::Enum(PBPASTE_PREFER_ENUM),
            ),
            "Prefer a specific data type",
        ),
    ]),
    CommandSpec::new("launchctl", "Interface with macOS launchd service manager")
        .with_platform(PlatformFilter::MACOS)
        .with_subcommands(LAUNCHCTL_SUBCOMMANDS),
    CommandSpec::new("defaults", "Access macOS user defaults preference system")
        .with_platform(PlatformFilter::MACOS)
        .with_subcommands(DEFAULTS_SUBCOMMANDS),
    CommandSpec::new(
        "xcode-select",
        "Manage active macOS Xcode developer directory",
    )
    .with_platform(PlatformFilter::MACOS)
    .with_flags(XCODE_SELECT_FLAGS),
    // Windows
    CommandSpec::new("winget", "Windows Package Manager CLI")
        .with_platform(PlatformFilter::WINDOWS)
        .with_flags(WINGET_FLAGS)
        .with_subcommands(WINGET_SUBCOMMANDS),
    CommandSpec::new("choco", "Chocolatey Windows package manager")
        .with_platform(PlatformFilter::WINDOWS)
        .with_flags(CHOCO_FLAGS)
        .with_subcommands(CHOCO_SUBCOMMANDS),
    CommandSpec::new("scoop", "Command-line installer for Windows")
        .with_platform(PlatformFilter::WINDOWS)
        .with_flags(SCOOP_FLAGS)
        .with_subcommands(SCOOP_SUBCOMMANDS),
    CommandSpec::new("wsl", "Windows Subsystem for Linux management CLI")
        .with_platform(PlatformFilter::WINDOWS)
        .with_flags(WSL_FLAGS),
    CommandSpec::new("netsh", "Windows network shell configuration tool")
        .with_platform(PlatformFilter::WINDOWS)
        .with_subcommands(NETSH_SUBCOMMANDS),
    CommandSpec::new("tasklist", "Display running processes on Windows")
        .with_platform(PlatformFilter::WINDOWS)
        .with_flags(TASKLIST_FLAGS),
    CommandSpec::new(
        "taskkill",
        "Terminate Windows processes by PID or image name",
    )
    .with_platform(PlatformFilter::WINDOWS)
    .with_flags(TASKKILL_FLAGS),
    CommandSpec::new(
        "icacls",
        "Display or modify Windows NTFS access control lists",
    )
    .with_platform(PlatformFilter::WINDOWS)
    .with_flags(ICACLS_FLAGS)
    .with_args(&[PATH_ARG_OPT]),
];
