//! Core Unix, networking, text-processing, archive, and file-transfer CLI specifications.
//!
//! Carefully distinguishes boolean flags (`rm -f`, `mkdir -p`, `tail -f`, `grep -i`) from
//! value-taking flags (`tail -n <lines>`, `tar -f <archive>`, `tar -C <dir>`, `curl -X <METHOD>`,
//! `find -type <f|d|l|s|p>`, `ssh -i <key>`) and tags OS-specific utilities (`ss`, `ip`, `free`
//! as `LINUX`; `lsof`, `doas`, `chown`, `df`, `du`, `pkill`, `man`, `sudo` as `UNIX`).

use crate::specs::POSIX_OR_FISH;
use crate::types::{
    ArgSpec, CommandSpec, DynamicProviderKind, EnumValue, FlagSpec, PlatformFilter, SubcommandSpec,
    ValueSource,
};

// ---------------------------------------------------------------------------
// Shared Argument Specs & Enumerations
// ---------------------------------------------------------------------------

const PATH_REQ: ArgSpec =
    ArgSpec::required("path", "File or directory path", ValueSource::PATH_ANY);
const PATHS_REQ: ArgSpec = ArgSpec::variadic(
    "path",
    "File or directory path(s)",
    true,
    ValueSource::PATH_ANY,
);
const PATHS_OPT: ArgSpec = ArgSpec::variadic(
    "path",
    "File or directory path(s)",
    false,
    ValueSource::PATH_ANY,
);
const FILES_OPT: ArgSpec = ArgSpec::variadic("file", "Input file(s)", false, ValueSource::PATH_ANY);
const FILE_REQ: ArgSpec = ArgSpec::required("file", "File path", ValueSource::PATH_ANY);
const DIR_REQ: ArgSpec = ArgSpec::required("dir", "Directory path", ValueSource::PATH_DIRS);
const DIRS_OPT: ArgSpec =
    ArgSpec::variadic("dir", "Directory path(s)", false, ValueSource::PATH_DIRS);
const DIRS_REQ: ArgSpec =
    ArgSpec::variadic("dir", "Directory path(s)", true, ValueSource::PATH_DIRS);
const ARCHIVE_ARG: ArgSpec =
    ArgSpec::required("archive", "Archive file path", ValueSource::PATH_ANY);
const ZIP_ARCHIVE_ARG: ArgSpec = ArgSpec::required(
    "archive",
    "ZIP archive path",
    ValueSource::path_with_extensions(&["zip"]),
);
const SSH_HOST_ARG: ArgSpec = ArgSpec::required(
    "host",
    "SSH host alias or user@hostname",
    ValueSource::Dynamic(DynamicProviderKind::SshHosts),
);
const SCP_TARGET_SOURCES: &[ValueSource] = &[
    ValueSource::Dynamic(DynamicProviderKind::SshHosts),
    ValueSource::PATH_ANY,
];
const RSYNC_TARGET_SOURCES: &[ValueSource] = &[
    ValueSource::PATH_ANY,
    ValueSource::Dynamic(DynamicProviderKind::SshHosts),
];
const PING_HOST_SOURCES: &[ValueSource] = &[
    ValueSource::Dynamic(DynamicProviderKind::SshHosts),
    ValueSource::Freeform,
];
const SIGNAL_ARG: ArgSpec = ArgSpec::required(
    "signal",
    "POSIX signal name or number",
    ValueSource::Dynamic(DynamicProviderKind::Signals),
);
const SHELL_CMD_OPT: ArgSpec = ArgSpec::variadic(
    "command",
    "Command to execute",
    false,
    ValueSource::Dynamic(DynamicProviderKind::ShellCommands),
);
const SHELL_CMD_REQ: ArgSpec = ArgSpec::required(
    "command",
    "Command to execute",
    ValueSource::Dynamic(DynamicProviderKind::ShellCommands),
);

const COLOR_AUTO_ENUM: &[EnumValue] = &[
    EnumValue::new("auto", "Enable color when writing to a terminal"),
    EnumValue::new("always", "Always emit ANSI color sequences"),
    EnumValue::new("never", "Disable color output"),
];

const FIND_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("f", "Regular file"),
    EnumValue::new("d", "Directory"),
    EnumValue::new("l", "Symbolic link"),
    EnumValue::new("s", "Socket"),
    EnumValue::new("p", "Named pipe (FIFO)"),
    EnumValue::new("b", "Block special device"),
    EnumValue::new("c", "Character special device"),
];

const FD_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("f", "Regular file"),
    EnumValue::new("d", "Directory"),
    EnumValue::new("l", "Symbolic link"),
    EnumValue::new("x", "Executable file"),
    EnumValue::new("e", "Empty file or directory"),
    EnumValue::new("s", "Socket"),
    EnumValue::new("p", "Named pipe"),
];

const RG_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("rust", "Rust source files (.rs)"),
    EnumValue::new("ts", "TypeScript files (.ts, .tsx)"),
    EnumValue::new("js", "JavaScript files (.js, .jsx, .mjs)"),
    EnumValue::new("py", "Python source files (.py)"),
    EnumValue::new("go", "Go source files (.go)"),
    EnumValue::new("c", "C source and header files"),
    EnumValue::new("cpp", "C++ source and header files"),
    EnumValue::new("json", "JSON files"),
    EnumValue::new("toml", "TOML files"),
    EnumValue::new("yaml", "YAML files"),
    EnumValue::new("md", "Markdown documentation"),
    EnumValue::new("sh", "Shell scripts"),
];

const CHMOD_MODE_ENUM: &[EnumValue] = &[
    EnumValue::new("+x", "Add execute permission for all"),
    EnumValue::new("-x", "Remove execute permission"),
    EnumValue::new("755", "rwxr-xr-x — standard executable / directory"),
    EnumValue::new("644", "rw-r--r-- — standard readable file"),
    EnumValue::new("600", "rw------- — private key / secret file"),
    EnumValue::new("700", "rwx------ — private directory (e.g. ~/.ssh)"),
    EnumValue::new("775", "rwxrwxr-x — group-writable directory"),
    EnumValue::new("664", "rw-rw-r-- — group-writable file"),
    EnumValue::new("u+x", "Add execute permission for owner only"),
    EnumValue::new("a+r", "Add read permission for all"),
];

const HTTP_METHOD_ENUM: &[EnumValue] = &[
    EnumValue::new("GET", "Retrieve a resource"),
    EnumValue::new("POST", "Submit data to create/process a resource"),
    EnumValue::new("PUT", "Replace a target resource"),
    EnumValue::new("PATCH", "Apply partial modifications to a resource"),
    EnumValue::new("DELETE", "Delete the specified resource"),
    EnumValue::new("HEAD", "Retrieve response headers only"),
    EnumValue::new("OPTIONS", "Describe communication options for target"),
];

const DNS_RECORD_ENUM: &[EnumValue] = &[
    EnumValue::new("A", "IPv4 address record"),
    EnumValue::new("AAAA", "IPv6 address record"),
    EnumValue::new("CNAME", "Canonical name alias"),
    EnumValue::new("MX", "Mail exchange record"),
    EnumValue::new("TXT", "Arbitrary text / SPF / DKIM record"),
    EnumValue::new("NS", "Authoritative nameserver"),
    EnumValue::new("SOA", "Start of authority"),
    EnumValue::new("SRV", "Service locator record"),
    EnumValue::new("PTR", "Reverse DNS pointer"),
    EnumValue::new("ANY", "All available records"),
];

const EZA_SORT_ENUM: &[EnumValue] = &[
    EnumValue::new("name", "Sort alphabetically by name"),
    EnumValue::new("size", "Sort by file size"),
    EnumValue::new("modified", "Sort by last modified time"),
    EnumValue::new("created", "Sort by creation time"),
    EnumValue::new("extension", "Sort by file extension"),
];

const BAT_PAGING_ENUM: &[EnumValue] = &[
    EnumValue::new("auto", "Page when output exceeds screen height"),
    EnumValue::new("never", "Never pipe output through pager"),
    EnumValue::new("always", "Always pipe output through pager"),
];

const FFMPEG_LOGLEVEL_ENUM: &[EnumValue] = &[
    EnumValue::new("quiet", "Show nothing at all"),
    EnumValue::new("error", "Show only errors"),
    EnumValue::new("warning", "Show warnings and errors"),
    EnumValue::new("info", "Standard informational output"),
    EnumValue::new("verbose", "Detailed processing info"),
    EnumValue::new("debug", "Full debug trace"),
];

// ---------------------------------------------------------------------------
// Linux `ip` Subcommands
// ---------------------------------------------------------------------------

const IP_ADDR_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("show", "Display protocol addresses", &[]),
    SubcommandSpec::simple("add", "Add new protocol address to device", &[]),
    SubcommandSpec::simple("del", "Delete protocol address from device", &[]),
    SubcommandSpec::simple("flush", "Flush protocol addresses", &[]),
];

const IP_LINK_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("show", "Display network device attributes", &[]),
    SubcommandSpec::simple("set", "Change device attributes (up, down, mtu, ...)", &[]),
    SubcommandSpec::simple("add", "Add virtual link interface", &[]),
    SubcommandSpec::simple("del", "Delete virtual link interface", &[]),
];

const IP_ROUTE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("show", "List routing table entries", &[]),
    SubcommandSpec::simple("get", "Get route for a single destination address", &[]),
    SubcommandSpec::simple("add", "Add new route", &[]),
    SubcommandSpec::simple("del", "Delete route", &[]),
    SubcommandSpec::simple("replace", "Change or add route", &[]),
    SubcommandSpec::simple("flush", "Flush routing tables", &[]),
];

const IP_NEIGH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("show", "Show ARP / NDP neighbor cache", &[]),
    SubcommandSpec::simple("add", "Add a neighbor entry", &[]),
    SubcommandSpec::simple("del", "Delete a neighbor entry", &[]),
    SubcommandSpec::simple("flush", "Flush neighbor entries", &[]),
];

const IP_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_nested(
        "addr",
        "Protocol (IP/IPv6) address management",
        &[],
        IP_ADDR_SUBCOMMANDS,
    )
    .with_aliases(&["a", "address"]),
    SubcommandSpec::with_nested(
        "link",
        "Network device configuration",
        &[],
        IP_LINK_SUBCOMMANDS,
    )
    .with_aliases(&["l"]),
    SubcommandSpec::with_nested(
        "route",
        "Routing table management",
        &[],
        IP_ROUTE_SUBCOMMANDS,
    )
    .with_aliases(&["r"]),
    SubcommandSpec::with_nested(
        "neigh",
        "ARP/NDP neighbor table management",
        &[],
        IP_NEIGH_SUBCOMMANDS,
    )
    .with_aliases(&["n", "neighbour"]),
];

// ---------------------------------------------------------------------------
// Exported Core Unix & Network Utility Catalog
// ---------------------------------------------------------------------------

pub static SPECS: &[CommandSpec] = &[
    CommandSpec::new("ls", "List directory contents")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::short_only("-l", "Use long listing format").common(),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Include entries starting with '.'",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-A"),
                Some("--almost-all"),
                "Include hidden entries except '.' and '..'",
            ),
            FlagSpec::bool_flag(
                Some("-h"),
                Some("--human-readable"),
                "Print human-readable sizes (K, M, G)",
            )
            .common(),
            FlagSpec::short_only("-la", "Long listing including hidden files").common(),
            FlagSpec::short_only("-lh", "Long listing with human-readable sizes"),
            FlagSpec::bool_flag(
                Some("-R"),
                Some("--recursive"),
                "List subdirectories recursively",
            ),
            FlagSpec::short_only("-t", "Sort by modification time, newest first"),
            FlagSpec::short_only("-S", "Sort by file size, largest first"),
            FlagSpec::bool_flag(Some("-r"), Some("--reverse"), "Reverse sort order"),
            FlagSpec::short_only("-1", "List one file per line"),
            FlagSpec::with_value(
                None,
                Some("--color"),
                ArgSpec::required(
                    "when",
                    "Colorize output",
                    ValueSource::Enum(COLOR_AUTO_ENUM),
                ),
                "Colorize output",
            ),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("cp", "Copy files and directories")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--recursive"),
                "Copy directories recursively",
            )
            .common(),
            FlagSpec::short_only("-R", "Copy directories recursively"),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--archive"),
                "Preserve structure, symlinks, and attributes",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Remove destination if it cannot be opened",
            )
            .conflicts_with(&["-i", "--interactive", "-n", "--no-clobber"]),
            FlagSpec::bool_flag(Some("-i"), Some("--interactive"), "Prompt before overwrite")
                .conflicts_with(&["-f", "--force", "-n", "--no-clobber"]),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--no-clobber"),
                "Do not overwrite existing files",
            )
            .conflicts_with(&["-f", "--force", "-i", "--interactive"]),
            FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Explain what is being done"),
            FlagSpec::bool_flag(
                Some("-u"),
                Some("--update"),
                "Copy only when source is newer",
            ),
            FlagSpec::short_only("-p", "Preserve mode, ownership, and timestamps"),
        ])
        .with_args(&[
            ArgSpec::required("source", "Source file or directory", ValueSource::PATH_ANY),
            ArgSpec::variadic(
                "dest",
                "Destination file or directory",
                true,
                ValueSource::PATH_ANY,
            ),
        ]),
    CommandSpec::new("mv", "Move or rename files and directories")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Do not prompt before overwriting",
            )
            .common()
            .conflicts_with(&["-i", "--interactive", "-n", "--no-clobber"]),
            FlagSpec::bool_flag(Some("-i"), Some("--interactive"), "Prompt before overwrite")
                .conflicts_with(&["-f", "--force", "-n", "--no-clobber"]),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--no-clobber"),
                "Do not overwrite existing files",
            )
            .conflicts_with(&["-f", "--force", "-i", "--interactive"]),
            FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Explain what is being done")
                .common(),
            FlagSpec::bool_flag(
                Some("-u"),
                Some("--update"),
                "Move only when source is newer",
            ),
        ])
        .with_args(&[
            ArgSpec::required("source", "Source file or directory", ValueSource::PATH_ANY),
            ArgSpec::variadic(
                "dest",
                "Destination file or directory",
                true,
                ValueSource::PATH_ANY,
            ),
        ]),
    CommandSpec::new("rm", "Remove files or directories")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--recursive"),
                "Remove directories and contents recursively",
            )
            .common(),
            FlagSpec::short_only("-R", "Remove directories and contents recursively"),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Ignore nonexistent files and never prompt",
            )
            .common()
            .conflicts_with(&["-i"]),
            FlagSpec::short_only("-i", "Prompt before every removal")
                .conflicts_with(&["-f", "--force"]),
            FlagSpec::bool_flag(Some("-d"), Some("--dir"), "Remove empty directories"),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Explain what is being removed",
            ),
            FlagSpec::short_only("-rf", "Force-remove directories and contents recursively")
                .common(),
        ])
        .with_args(&[PATHS_REQ]),
    CommandSpec::new("mkdir", "Create directories")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--parents"),
                "Create parent directories as needed without error",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Print a message for each created directory",
            ),
            FlagSpec::with_value(
                Some("-m"),
                Some("--mode"),
                ArgSpec::required(
                    "mode",
                    "Directory permission mode",
                    ValueSource::Enum(CHMOD_MODE_ENUM),
                ),
                "Set file mode (as in chmod)",
            ),
        ])
        .with_args(&[ArgSpec::variadic(
            "dir",
            "Directory path(s) to create",
            true,
            ValueSource::PATH_ANY,
        )]),
    CommandSpec::new("rmdir", "Remove empty directories")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--parents"),
                "Remove directory and its ancestors",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Output a diagnostic for every directory processed",
            ),
            FlagSpec::long_only(
                "--ignore-fail-on-non-empty",
                "Ignore failures solely because a directory is non-empty",
            ),
        ])
        .with_args(&[DIRS_REQ]),
    CommandSpec::new(
        "touch",
        "Create empty files or update access/modification timestamps",
    )
    .with_platform(POSIX_OR_FISH)
    .with_flags(&[
        FlagSpec::bool_flag(Some("-c"), Some("--no-create"), "Do not create any files"),
        FlagSpec::short_only("-a", "Change only the access time"),
        FlagSpec::short_only("-m", "Change only the modification time"),
        FlagSpec::with_value(
            Some("-r"),
            Some("--reference"),
            FILE_REQ,
            "Use this file's times instead of current time",
        ),
        FlagSpec::with_value(
            Some("-d"),
            Some("--date"),
            ArgSpec::required("date", "Date string", ValueSource::Freeform),
            "Parse date string and use instead of current time",
        ),
    ])
    .with_args(&[PATHS_REQ]),
    CommandSpec::new("cat", "Concatenate and print files to standard output")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(Some("-n"), Some("--number"), "Number all output lines").common(),
            FlagSpec::bool_flag(
                Some("-b"),
                Some("--number-nonblank"),
                "Number nonempty output lines",
            ),
            FlagSpec::bool_flag(
                Some("-A"),
                Some("--show-all"),
                "Show all non-printing characters",
            ),
            FlagSpec::bool_flag(
                Some("-E"),
                Some("--show-ends"),
                "Display $ at end of each line",
            ),
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--squeeze-blank"),
                "Suppress repeated empty lines",
            ),
        ])
        .with_args(&[FILES_OPT]),
    CommandSpec::new("head", "Output the first part of files")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::with_value(
                Some("-n"),
                Some("--lines"),
                ArgSpec::required("lines", "Number of lines to print", ValueSource::Freeform),
                "Print the first N lines",
            )
            .common(),
            FlagSpec::with_value(
                Some("-c"),
                Some("--bytes"),
                ArgSpec::required("bytes", "Number of bytes to print", ValueSource::Freeform),
                "Print the first N bytes",
            ),
            FlagSpec::bool_flag(
                Some("-q"),
                Some("--quiet"),
                "Never print headers giving file names",
            ),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Always print headers giving file names",
            ),
        ])
        .with_args(&[FILES_OPT]),
    CommandSpec::new("tail", "Output the last part of files or follow live logs")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--follow"),
                "Output appended data as the file grows",
            )
            .common(),
            FlagSpec::short_only("-F", "Follow by filename, retrying across log rotation"),
            FlagSpec::with_value(
                Some("-n"),
                Some("--lines"),
                ArgSpec::required("lines", "Number of lines from end", ValueSource::Freeform),
                "Output the last N lines",
            )
            .common(),
            FlagSpec::with_value(
                Some("-c"),
                Some("--bytes"),
                ArgSpec::required("bytes", "Number of bytes from end", ValueSource::Freeform),
                "Output the last N bytes",
            ),
            FlagSpec::bool_flag(
                Some("-q"),
                Some("--quiet"),
                "Never output file name headers",
            ),
            FlagSpec::with_value(
                None,
                Some("--pid"),
                ArgSpec::required("pid", "Process ID", ValueSource::Freeform),
                "Terminate after process PID dies (with -f)",
            ),
        ])
        .with_args(&[FILES_OPT]),
    CommandSpec::new(
        "less",
        "Interactive terminal pager for viewing files and streams",
    )
    .with_platform(POSIX_OR_FISH)
    .with_flags(&[
        FlagSpec::bool_flag(
            Some("-R"),
            Some("--RAW-CONTROL-CHARS"),
            "Render ANSI color escape sequences",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-S"),
            Some("--chop-long-lines"),
            "Truncate long lines instead of wrapping",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-F"),
            Some("--quit-if-one-screen"),
            "Quit immediately if entire output fits one screen",
        ),
        FlagSpec::bool_flag(Some("-N"), Some("--LINE-NUMBERS"), "Show line numbers"),
        FlagSpec::bool_flag(
            Some("-X"),
            Some("--no-init"),
            "Leave content on screen after exiting",
        ),
        FlagSpec::bool_flag(Some("-i"), Some("--ignore-case"), "Ignore case in searches"),
    ])
    .with_args(&[FILES_OPT]),
    CommandSpec::new("grep", "Search files for lines matching a pattern")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--recursive"),
                "Search directories recursively",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-R"),
                Some("--dereference-recursive"),
                "Search recursively following symlinks",
            ),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--line-number"),
                "Prefix each match with line number",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--ignore-case"),
                "Ignore case distinctions",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-E"),
                Some("--extended-regexp"),
                "Interpret pattern as extended regex",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-F"),
                Some("--fixed-strings"),
                "Interpret pattern as literal strings",
            ),
            FlagSpec::bool_flag(
                Some("-P"),
                Some("--perl-regexp"),
                "Interpret pattern as PCRE regex",
            ),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--invert-match"),
                "Select non-matching lines",
            ),
            FlagSpec::bool_flag(
                Some("-l"),
                Some("--files-with-matches"),
                "Print only names of matching files",
            ),
            FlagSpec::bool_flag(
                Some("-c"),
                Some("--count"),
                "Print count of matching lines per file",
            ),
            FlagSpec::bool_flag(Some("-w"), Some("--word-regexp"), "Match whole words only"),
            FlagSpec::bool_flag(
                Some("-o"),
                Some("--only-matching"),
                "Show only matched portion of lines",
            ),
            FlagSpec::with_value(
                Some("-A"),
                Some("--after-context"),
                ArgSpec::required("n", "Lines after match", ValueSource::Freeform),
                "Print N lines of trailing context",
            ),
            FlagSpec::with_value(
                Some("-B"),
                Some("--before-context"),
                ArgSpec::required("n", "Lines before match", ValueSource::Freeform),
                "Print N lines of leading context",
            ),
            FlagSpec::with_value(
                Some("-C"),
                Some("--context"),
                ArgSpec::required("n", "Context lines", ValueSource::Freeform),
                "Print N lines of surrounding context",
            ),
            FlagSpec::with_value(
                Some("-e"),
                Some("--regexp"),
                ArgSpec::required("pattern", "Regex pattern", ValueSource::Freeform),
                "Use pattern for matching",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                FILE_REQ,
                "Obtain patterns from file",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--include"),
                ArgSpec::required("glob", "File glob", ValueSource::Freeform),
                "Search only files matching glob",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--exclude"),
                ArgSpec::required("glob", "File glob", ValueSource::Freeform),
                "Skip files matching glob",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--exclude-dir"),
                ArgSpec::required("dir", "Directory glob", ValueSource::Freeform),
                "Skip directories matching glob",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--color"),
                ArgSpec::required("when", "Color mode", ValueSource::Enum(COLOR_AUTO_ENUM)),
                "Highlight matches",
            ),
        ])
        .with_args(&[
            ArgSpec::required("pattern", "Search regex pattern", ValueSource::Freeform),
            PATHS_OPT,
        ]),
    CommandSpec::new("rg", "Ripgrep — ultra-fast recursive regex search")
        .with_flags(&[
            FlagSpec::bool_flag(Some("-i"), Some("--ignore-case"), "Case-insensitive search")
                .common(),
            FlagSpec::bool_flag(
                Some("-S"),
                Some("--smart-case"),
                "Case-insensitive unless pattern has uppercase",
            ),
            FlagSpec::bool_flag(
                Some("-F"),
                Some("--fixed-strings"),
                "Treat pattern as literal string",
            ),
            FlagSpec::bool_flag(
                Some("-w"),
                Some("--word-regexp"),
                "Only show matches surrounded by word boundaries",
            ),
            FlagSpec::bool_flag(
                Some("-l"),
                Some("--files-with-matches"),
                "Print only paths with at least one match",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-c"),
                Some("--count"),
                "Show count of matching lines per file",
            ),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--invert-match"),
                "Show lines that do not match",
            ),
            FlagSpec::with_value(
                Some("-g"),
                Some("--glob"),
                ArgSpec::required(
                    "glob",
                    "Include/exclude glob (!negate)",
                    ValueSource::Freeform,
                ),
                "Include or exclude files matching glob",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-t"),
                Some("--type"),
                ArgSpec::required("type", "File type filter", ValueSource::Enum(RG_TYPE_ENUM)),
                "Only search files matching type",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-T"),
                Some("--type-not"),
                ArgSpec::required(
                    "type",
                    "Excluded file type",
                    ValueSource::Enum(RG_TYPE_ENUM),
                ),
                "Exclude files matching type",
            )
            .repeatable(),
            FlagSpec::long_only("--hidden", "Search hidden files and directories").common(),
            FlagSpec::long_only("--no-ignore", "Do not respect .gitignore files"),
            FlagSpec::bool_flag(
                Some("-u"),
                Some("--unrestricted"),
                "Reduce smart filtering (repeat up to -uuu)",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-A"),
                Some("--after-context"),
                ArgSpec::required("n", "Lines after", ValueSource::Freeform),
                "Show N lines after each match",
            ),
            FlagSpec::with_value(
                Some("-B"),
                Some("--before-context"),
                ArgSpec::required("n", "Lines before", ValueSource::Freeform),
                "Show N lines before each match",
            ),
            FlagSpec::with_value(
                Some("-C"),
                Some("--context"),
                ArgSpec::required("n", "Context lines", ValueSource::Freeform),
                "Show N lines before and after each match",
            ),
            FlagSpec::long_only("--files", "Print each file that would be searched"),
            FlagSpec::long_only("--json", "Print results in JSON Lines format"),
            FlagSpec::with_value(
                None,
                Some("--color"),
                ArgSpec::required("when", "Color mode", ValueSource::Enum(COLOR_AUTO_ENUM)),
                "Controls when to use colors",
            ),
        ])
        .with_args(&[
            ArgSpec::required("pattern", "Regex search pattern", ValueSource::Freeform),
            PATHS_OPT,
        ]),
    CommandSpec::new("fd", "Fast, user-friendly alternative to find")
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-H"),
                Some("--hidden"),
                "Include hidden files and directories",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-I"),
                Some("--no-ignore"),
                "Show results from ignored files",
            )
            .common(),
            FlagSpec::with_value(
                Some("-t"),
                Some("--type"),
                ArgSpec::required("type", "Entry type", ValueSource::Enum(FD_TYPE_ENUM)),
                "Filter by entry type (f, d, l, x, e)",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-e"),
                Some("--extension"),
                ArgSpec::required("ext", "File extension (e.g. rs)", ValueSource::Freeform),
                "Filter by file extension",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-E"),
                Some("--exclude"),
                ArgSpec::required("glob", "Exclude pattern", ValueSource::Freeform),
                "Exclude entries matching glob",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-d"),
                Some("--max-depth"),
                ArgSpec::required("depth", "Maximum search depth", ValueSource::Freeform),
                "Set maximum directory traversal depth",
            ),
            FlagSpec::bool_flag(Some("-i"), Some("--ignore-case"), "Case-insensitive search"),
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--case-sensitive"),
                "Case-sensitive search",
            ),
            FlagSpec::bool_flag(
                Some("-F"),
                Some("--fixed-strings"),
                "Treat pattern as literal string",
            ),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--absolute-path"),
                "Show absolute instead of relative paths",
            ),
            FlagSpec::with_value(
                Some("-x"),
                Some("--exec"),
                SHELL_CMD_REQ,
                "Execute a command for each search result",
            ),
            FlagSpec::with_value(
                Some("-X"),
                Some("--exec-batch"),
                SHELL_CMD_REQ,
                "Execute a command with all results at once",
            ),
        ])
        .with_args(&[
            ArgSpec::optional(
                "pattern",
                "Search regex or glob pattern",
                ValueSource::Freeform,
            ),
            DIRS_OPT,
        ]),
    CommandSpec::new("find", "Search for files in a directory hierarchy")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::with_value(
                Some("-name"),
                None,
                ArgSpec::required("pattern", "Filename glob pattern", ValueSource::Freeform),
                "Match base filename case-sensitively",
            )
            .common(),
            FlagSpec::with_value(
                Some("-iname"),
                None,
                ArgSpec::required("pattern", "Filename glob pattern", ValueSource::Freeform),
                "Match base filename case-insensitively",
            ),
            FlagSpec::with_value(
                Some("-type"),
                None,
                ArgSpec::required("type", "File type", ValueSource::Enum(FIND_TYPE_ENUM)),
                "Match entry type (f, d, l, s, p)",
            )
            .common(),
            FlagSpec::with_value(
                Some("-maxdepth"),
                None,
                ArgSpec::required("levels", "Maximum directory depth", ValueSource::Freeform),
                "Descend at most N directory levels",
            )
            .common(),
            FlagSpec::with_value(
                Some("-mindepth"),
                None,
                ArgSpec::required("levels", "Minimum directory depth", ValueSource::Freeform),
                "Do not apply tests at levels less than N",
            ),
            FlagSpec::with_value(
                Some("-size"),
                None,
                ArgSpec::required("size", "Size spec (e.g. +10M)", ValueSource::Freeform),
                "Filter by file size",
            ),
            FlagSpec::with_value(
                Some("-mtime"),
                None,
                ArgSpec::required(
                    "days",
                    "Modified days (e.g. -7, +30)",
                    ValueSource::Freeform,
                ),
                "Filter by modification time in days",
            ),
            FlagSpec::with_value(
                Some("-mmin"),
                None,
                ArgSpec::required("mins", "Modified minutes (e.g. -60)", ValueSource::Freeform),
                "Filter by modification time in minutes",
            ),
            FlagSpec::with_value(
                Some("-perm"),
                None,
                ArgSpec::required("mode", "Permission mask", ValueSource::Freeform),
                "Match permission bits",
            ),
            FlagSpec::short_only("-empty", "Match empty files or directories"),
            FlagSpec::short_only("-not", "Negate following predicate"),
            FlagSpec::short_only("-delete", "Delete matched files"),
            FlagSpec::short_only("-print0", "Print full path terminated by NUL byte"),
            FlagSpec::with_value(
                Some("-exec"),
                None,
                SHELL_CMD_REQ,
                "Execute command on matched paths (end with \\;)",
            ),
        ])
        .with_args(&[DIRS_OPT]),
    CommandSpec::new("sed", "Stream editor for filtering and transforming text")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(Some("-i"), Some("--in-place"), "Edit files in place").common(),
            FlagSpec::bool_flag(
                Some("-E"),
                Some("--regexp-extended"),
                "Use extended regular expressions",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--quiet"),
                "Suppress automatic printing of pattern space",
            )
            .common(),
            FlagSpec::with_value(
                Some("-e"),
                Some("--expression"),
                ArgSpec::required("script", "sed editing script", ValueSource::Freeform),
                "Add script to commands to be executed",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                FILE_REQ,
                "Add contents of script file to commands",
            )
            .repeatable(),
        ])
        .with_args(&[
            ArgSpec::required(
                "script",
                "sed expression (e.g. 's/old/new/g')",
                ValueSource::Freeform,
            ),
            FILES_OPT,
        ]),
    CommandSpec::new("awk", "Pattern scanning and text processing language")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::with_value(
                Some("-F"),
                Some("--field-separator"),
                ArgSpec::required("sep", "Input field delimiter", ValueSource::Freeform),
                "Use sep as input field separator",
            )
            .common(),
            FlagSpec::with_value(
                Some("-v"),
                Some("--assign"),
                ArgSpec::required("var=val", "Variable assignment", ValueSource::Freeform),
                "Assign variable before program execution",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                FILE_REQ,
                "Read awk program from file",
            )
            .repeatable(),
        ])
        .with_args(&[
            ArgSpec::required(
                "program",
                "awk program (e.g. '{print $1}')",
                ValueSource::Freeform,
            ),
            FILES_OPT,
        ]),
    CommandSpec::new(
        "xargs",
        "Build and execute command lines from standard input",
    )
    .with_platform(POSIX_OR_FISH)
    .with_flags(&[
        FlagSpec::bool_flag(
            Some("-0"),
            Some("--null"),
            "Input items are terminated by NUL byte",
        )
        .common(),
        FlagSpec::with_value(
            Some("-n"),
            Some("--max-args"),
            ArgSpec::required("n", "Max arguments per invocation", ValueSource::Freeform),
            "Use at most N arguments per command",
        )
        .common(),
        FlagSpec::with_value(
            Some("-P"),
            Some("--max-procs"),
            ArgSpec::required("n", "Max parallel processes", ValueSource::Freeform),
            "Run up to N processes at a time",
        )
        .common(),
        FlagSpec::with_value(
            Some("-I"),
            None,
            ArgSpec::required(
                "replace-str",
                "Placeholder token (e.g. {})",
                ValueSource::Freeform,
            ),
            "Replace occurrences of placeholder in command",
        )
        .common(),
        FlagSpec::with_value(
            Some("-L"),
            Some("--max-lines"),
            ArgSpec::required("n", "Max input lines", ValueSource::Freeform),
            "Use at most N non-blank input lines per command",
        ),
        FlagSpec::with_value(
            Some("-d"),
            Some("--delimiter"),
            ArgSpec::required("delim", "Input delimiter character", ValueSource::Freeform),
            "Specify input item delimiter",
        ),
        FlagSpec::bool_flag(
            Some("-r"),
            Some("--no-run-if-empty"),
            "Do not run command if stdin is empty",
        ),
        FlagSpec::bool_flag(
            Some("-t"),
            Some("--verbose"),
            "Print command line before executing",
        ),
        FlagSpec::bool_flag(
            Some("-p"),
            Some("--interactive"),
            "Prompt before running each command",
        ),
        FlagSpec::with_value(
            Some("-a"),
            Some("--arg-file"),
            FILE_REQ,
            "Read items from file instead of stdin",
        ),
    ])
    .with_args(&[SHELL_CMD_OPT]),
    CommandSpec::new("tar", "Create, inspect, or extract tape archives")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-xzvf"),
                None,
                ARCHIVE_ARG,
                "Extract gzip archive verbosely",
            )
            .common()
            .conflicts_with(&["-czvf", "-xvf", "-tf", "-c", "--create", "-t", "--list"]),
            FlagSpec::with_value(
                Some("-czvf"),
                None,
                ARCHIVE_ARG,
                "Create gzip archive verbosely",
            )
            .common()
            .conflicts_with(&[
                "-xzvf",
                "-xvf",
                "-tf",
                "-x",
                "--extract",
                "-t",
                "--list",
            ]),
            FlagSpec::with_value(
                Some("-xvf"),
                None,
                ARCHIVE_ARG,
                "Extract archive verbosely (auto-detect compression)",
            )
            .common()
            .conflicts_with(&["-czvf", "-tf", "-c", "--create", "-t", "--list"]),
            FlagSpec::with_value(
                Some("-tf"),
                None,
                ARCHIVE_ARG,
                "List contents of an archive",
            )
            .common()
            .conflicts_with(&[
                "-xzvf",
                "-czvf",
                "-xvf",
                "-x",
                "--extract",
                "-c",
                "--create",
            ]),
            FlagSpec::bool_flag(Some("-x"), Some("--extract"), "Extract files from archive")
                .conflicts_with(&["-c", "--create", "-t", "--list"]),
            FlagSpec::bool_flag(Some("-c"), Some("--create"), "Create a new archive")
                .conflicts_with(&["-x", "--extract", "-t", "--list"]),
            FlagSpec::bool_flag(Some("-t"), Some("--list"), "List contents of archive")
                .conflicts_with(&["-x", "--extract", "-c", "--create"]),
            FlagSpec::bool_flag(Some("-z"), Some("--gzip"), "Filter archive through gzip")
                .conflicts_with(&["-j", "--bzip2", "-J", "--xz"]),
            FlagSpec::bool_flag(Some("-j"), Some("--bzip2"), "Filter archive through bzip2")
                .conflicts_with(&["-z", "--gzip", "-J", "--xz"]),
            FlagSpec::bool_flag(Some("-J"), Some("--xz"), "Filter archive through xz")
                .conflicts_with(&["-z", "--gzip", "-j", "--bzip2"]),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Verbosely list files processed",
            ),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                ARCHIVE_ARG,
                "Use specified archive file",
            )
            .common(),
            FlagSpec::with_value(
                Some("-C"),
                Some("--directory"),
                DIR_REQ,
                "Change to directory before archiving/extracting",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--strip-components"),
                ArgSpec::required(
                    "n",
                    "Leading path components to strip",
                    ValueSource::Freeform,
                ),
                "Strip N leading path components on extract",
            ),
            FlagSpec::with_value(
                None,
                Some("--exclude"),
                ArgSpec::required("pattern", "Exclude pattern", ValueSource::Freeform),
                "Exclude files matching pattern",
            )
            .repeatable(),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("zip", "Package and compress files into a ZIP archive")
        .with_flags(&[
            FlagSpec::short_only("-r", "Travel directory structure recursively").common(),
            FlagSpec::short_only("-q", "Quiet operation"),
            FlagSpec::short_only("-v", "Verbose mode"),
            FlagSpec::short_only("-e", "Encrypt archive with password"),
            FlagSpec::short_only("-9", "Maximum compression level"),
            FlagSpec::short_only("-u", "Update changed or new files"),
            FlagSpec::with_value(
                Some("-x"),
                None,
                ArgSpec::required("pattern", "Exclude glob", ValueSource::Freeform),
                "Exclude specified files",
            )
            .repeatable(),
        ])
        .with_args(&[ZIP_ARCHIVE_ARG, PATHS_REQ]),
    CommandSpec::new(
        "unzip",
        "List, test, and extract compressed files in a ZIP archive",
    )
    .with_flags(&[
        FlagSpec::with_value(
            Some("-d"),
            None,
            DIR_REQ,
            "Extract files into target directory",
        )
        .common(),
        FlagSpec::short_only("-l", "List archive files without extracting").common(),
        FlagSpec::short_only("-o", "Overwrite existing files without prompting")
            .conflicts_with(&["-n"]),
        FlagSpec::short_only("-n", "Never overwrite existing files").conflicts_with(&["-o"]),
        FlagSpec::short_only("-q", "Perform operations quietly"),
        FlagSpec::short_only("-t", "Test compressed archive integrity"),
    ])
    .with_args(&[ZIP_ARCHIVE_ARG]),
    CommandSpec::new("chmod", "Change file mode permissions")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-R"),
                Some("--recursive"),
                "Change files and directories recursively",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Output a diagnostic for every file processed",
            ),
            FlagSpec::bool_flag(
                Some("-c"),
                Some("--changes"),
                "Report only when a change is made",
            ),
            FlagSpec::with_value(
                None,
                Some("--reference"),
                FILE_REQ,
                "Use reference file's mode",
            ),
        ])
        .with_args(&[
            ArgSpec::required(
                "mode",
                "Symbolic or octal permission mode",
                ValueSource::Enum(CHMOD_MODE_ENUM),
            ),
            PATHS_REQ,
        ]),
    CommandSpec::new("chown", "Change file owner and group")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-R"),
                Some("--recursive"),
                "Operate on files and directories recursively",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Output a diagnostic for every file processed",
            ),
            FlagSpec::bool_flag(
                Some("-h"),
                Some("--no-dereference"),
                "Affect symbolic links instead of referenced files",
            ),
            FlagSpec::with_value(
                None,
                Some("--reference"),
                FILE_REQ,
                "Use reference file's owner and group",
            ),
        ])
        .with_args(&[
            ArgSpec::required(
                "owner[:group]",
                "New owner and optional group",
                ValueSource::Freeform,
            ),
            PATHS_REQ,
        ]),
    CommandSpec::new("ln", "Create hard or symbolic links between files")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--symbolic"),
                "Make symbolic links instead of hard links",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Remove existing destination files",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--no-dereference"),
                "Treat link_name as normal file if symlink to dir",
            ),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Print name of each linked file",
            ),
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--relative"),
                "Create symbolic links relative to link location",
            ),
        ])
        .with_args(&[
            ArgSpec::required(
                "target",
                "Existing target file or directory",
                ValueSource::PATH_ANY,
            ),
            ArgSpec::optional("link-name", "Destination link path", ValueSource::PATH_ANY),
        ]),
    CommandSpec::new("ps", "Report a snapshot of current processes")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::short_only("-ef", "Full-format listing of every process").common(),
            FlagSpec::short_only("-aux", "BSD-style listing of all user processes").common(),
            FlagSpec::short_only("-e", "Select all processes"),
            FlagSpec::short_only("-f", "Do full-format listing"),
            FlagSpec::with_value(
                Some("-p"),
                None,
                ArgSpec::required("pid", "Process ID(s)", ValueSource::Freeform),
                "Select by PID",
            ),
            FlagSpec::with_value(
                Some("-u"),
                None,
                ArgSpec::required("user", "Effective user", ValueSource::Freeform),
                "Select by effective username or ID",
            ),
            FlagSpec::with_value(
                Some("-o"),
                None,
                ArgSpec::required("format", "Output columns", ValueSource::Freeform),
                "User-defined output format",
            ),
            FlagSpec::long_only("--forest", "ASCII art process tree"),
        ]),
    CommandSpec::new("kill", "Send a signal to process(es) by PID")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::with_value(
                Some("-s"),
                Some("--signal"),
                SIGNAL_ARG,
                "Specify signal to send",
            )
            .common(),
            FlagSpec::bool_flag(Some("-l"), Some("--list"), "List available signal names").common(),
            FlagSpec::short_only("-9", "Force-kill immediately (SIGKILL)").common(),
            FlagSpec::short_only("-15", "Graceful termination (SIGTERM)"),
            FlagSpec::short_only("-TERM", "Send SIGTERM"),
            FlagSpec::short_only("-KILL", "Send SIGKILL"),
            FlagSpec::short_only("-HUP", "Send SIGHUP (reload)"),
        ])
        .with_args(&[ArgSpec::variadic(
            "pid",
            "Target process ID(s)",
            true,
            ValueSource::Freeform,
        )]),
    CommandSpec::new(
        "pkill",
        "Signal processes matching a name or command-line pattern",
    )
    .with_platform(PlatformFilter::UNIX)
    .with_flags(&[
        FlagSpec::bool_flag(
            Some("-f"),
            Some("--full"),
            "Match against full command line",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-i"),
            Some("--ignore-case"),
            "Match pattern case-insensitively",
        ),
        FlagSpec::bool_flag(Some("-x"), Some("--exact"), "Match process name exactly"),
        FlagSpec::bool_flag(Some("-e"), Some("--echo"), "Display what is killed"),
        FlagSpec::with_value(None, Some("--signal"), SIGNAL_ARG, "Signal to send").common(),
        FlagSpec::short_only("-9", "Send SIGKILL"),
        FlagSpec::with_value(
            Some("-u"),
            None,
            ArgSpec::required("user", "Effective user", ValueSource::Freeform),
            "Match processes owned by user",
        ),
    ])
    .with_args(&[ArgSpec::required(
        "pattern",
        "Process name or regex pattern",
        ValueSource::Freeform,
    )]),
    CommandSpec::new("df", "Report filesystem disk space usage")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-h"),
                Some("--human-readable"),
                "Print sizes in powers of 1024 (e.g. 1.2G)",
            )
            .common(),
            FlagSpec::bool_flag(Some("-T"), Some("--print-type"), "Print filesystem type").common(),
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--inodes"),
                "List inode usage instead of block usage",
            ),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Include pseudo and inaccessible filesystems",
            ),
            FlagSpec::bool_flag(
                Some("-l"),
                Some("--local"),
                "Limit listing to local filesystems",
            ),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("du", "Estimate file and directory disk space usage")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::short_only("-sh", "Human-readable total summary for each argument").common(),
            FlagSpec::bool_flag(
                Some("-h"),
                Some("--human-readable"),
                "Print human-readable sizes",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--summarize"),
                "Display only a total for each argument",
            )
            .common(),
            FlagSpec::with_value(
                Some("-d"),
                Some("--max-depth"),
                ArgSpec::required("n", "Maximum directory depth", ValueSource::Freeform),
                "Print totals up to depth N",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Write counts for all files, not just directories",
            ),
            FlagSpec::bool_flag(Some("-c"), Some("--total"), "Produce a grand total"),
            FlagSpec::with_value(
                None,
                Some("--exclude"),
                ArgSpec::required("pattern", "Exclude pattern", ValueSource::Freeform),
                "Exclude files matching pattern",
            )
            .repeatable(),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("free", "Display amount of free and used memory on Linux")
        .with_platform(PlatformFilter::LINUX)
        .with_flags(&[
            FlagSpec::bool_flag(Some("-h"), Some("--human"), "Show human-readable output").common(),
            FlagSpec::bool_flag(Some("-m"), Some("--mebi"), "Display output in mebibytes"),
            FlagSpec::bool_flag(Some("-g"), Some("--gibi"), "Display output in gibibytes"),
            FlagSpec::bool_flag(
                Some("-t"),
                Some("--total"),
                "Display a line showing column totals",
            ),
            FlagSpec::bool_flag(
                Some("-w"),
                Some("--wide"),
                "Show buffers and cache in separate columns",
            ),
            FlagSpec::with_value(
                Some("-s"),
                Some("--seconds"),
                ArgSpec::required(
                    "delay",
                    "Refresh interval in seconds",
                    ValueSource::Freeform,
                ),
                "Continuously display every N seconds",
            ),
        ]),
    CommandSpec::new(
        "ss",
        "Investigate Linux network sockets (modern replacement for netstat)",
    )
    .with_platform(PlatformFilter::LINUX)
    .with_flags(&[
        FlagSpec::short_only(
            "-tulpn",
            "Show listening TCP/UDP sockets with numeric ports and processes",
        )
        .common(),
        FlagSpec::short_only("-tuln", "Show listening TCP/UDP sockets numerically").common(),
        FlagSpec::bool_flag(Some("-t"), Some("--tcp"), "Display TCP sockets").common(),
        FlagSpec::bool_flag(Some("-u"), Some("--udp"), "Display UDP sockets").common(),
        FlagSpec::bool_flag(
            Some("-l"),
            Some("--listening"),
            "Display only listening sockets",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-n"),
            Some("--numeric"),
            "Do not resolve service names",
        )
        .common(),
        FlagSpec::bool_flag(Some("-p"), Some("--processes"), "Show process using socket").common(),
        FlagSpec::bool_flag(
            Some("-a"),
            Some("--all"),
            "Display both listening and non-listening sockets",
        ),
        FlagSpec::bool_flag(Some("-s"), Some("--summary"), "Print summary statistics"),
        FlagSpec::bool_flag(Some("-4"), Some("--ipv4"), "Display only IPv4 sockets"),
        FlagSpec::bool_flag(Some("-6"), Some("--ipv6"), "Display only IPv6 sockets"),
    ]),
    CommandSpec::new(
        "ip",
        "Show / manipulate Linux routing, network devices, and interfaces",
    )
    .with_platform(PlatformFilter::LINUX)
    .with_flags(&[
        FlagSpec::bool_flag(
            Some("-br"),
            Some("--brief"),
            "Print basic information in tabular form",
        )
        .common(),
        FlagSpec::bool_flag(Some("-c"), Some("--color"), "Colorize output").common(),
        FlagSpec::bool_flag(Some("-j"), Some("--json"), "Output results in JSON format"),
        FlagSpec::short_only("-4", "Use IPv4 family only"),
        FlagSpec::short_only("-6", "Use IPv6 family only"),
        FlagSpec::bool_flag(Some("-s"), Some("--stats"), "Output more statistics"),
    ])
    .with_subcommands(IP_SUBCOMMANDS),
    CommandSpec::new("lsof", "List open files and network sockets")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::with_value(
                Some("-i"),
                None,
                ArgSpec::required(
                    "spec",
                    "Address/port filter (e.g. :8080, tcp:443)",
                    ValueSource::Freeform,
                ),
                "List open network files matching spec",
            )
            .common(),
            FlagSpec::with_value(
                Some("-p"),
                None,
                ArgSpec::required("pid", "Process ID(s)", ValueSource::Freeform),
                "List files opened by PID(s)",
            )
            .common(),
            FlagSpec::with_value(
                Some("-u"),
                None,
                ArgSpec::required("user", "Username or UID", ValueSource::Freeform),
                "List files opened by user",
            ),
            FlagSpec::short_only("-P", "Inhibit conversion of port numbers to port names").common(),
            FlagSpec::short_only("-n", "Inhibit conversion of network numbers to host names")
                .common(),
            FlagSpec::short_only("-t", "Terse output with PIDs only (for piping to kill)"),
            FlagSpec::with_value(
                Some("+D"),
                None,
                DIR_REQ,
                "Search recursively for open files under directory",
            ),
        ]),
    CommandSpec::new(
        "curl",
        "Transfer data from or to a server over HTTP, HTTPS, FTP, and more",
    )
    .with_flags(&[
        FlagSpec::with_value(
            Some("-X"),
            Some("--request"),
            ArgSpec::required(
                "method",
                "HTTP request method",
                ValueSource::Enum(HTTP_METHOD_ENUM),
            ),
            "Specify custom HTTP request method",
        )
        .common(),
        FlagSpec::with_value(
            Some("-H"),
            Some("--header"),
            ArgSpec::required(
                "header",
                "HTTP header (e.g. 'Content-Type: application/json')",
                ValueSource::Freeform,
            ),
            "Pass custom header(s) to server",
        )
        .common()
        .repeatable(),
        FlagSpec::with_value(
            Some("-d"),
            Some("--data"),
            ArgSpec::required("data", "HTTP POST request body", ValueSource::Freeform),
            "Send specified data in POST request",
        )
        .common()
        .repeatable(),
        FlagSpec::with_value(
            None,
            Some("--json"),
            ArgSpec::required("json", "JSON payload or @file", ValueSource::Freeform),
            "Send JSON body with Content-Type & Accept headers",
        ),
        FlagSpec::with_value(
            Some("-F"),
            Some("--form"),
            ArgSpec::required(
                "name=content",
                "Multipart form field",
                ValueSource::Freeform,
            ),
            "Specify multipart/form-data payload",
        )
        .repeatable(),
        FlagSpec::with_value(
            Some("-o"),
            Some("--output"),
            FILE_REQ,
            "Write output to file instead of stdout",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-O"),
            Some("--remote-name"),
            "Write output to local file named like remote file",
        ),
        FlagSpec::bool_flag(Some("-L"), Some("--location"), "Follow HTTP 3xx redirects").common(),
        FlagSpec::bool_flag(
            Some("-s"),
            Some("--silent"),
            "Silent mode (hide progress meter)",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-S"),
            Some("--show-error"),
            "Show error even when -s is used",
        ),
        FlagSpec::bool_flag(
            Some("-f"),
            Some("--fail"),
            "Fail silently on HTTP 4xx/5xx errors",
        ),
        FlagSpec::bool_flag(
            Some("-i"),
            Some("--include"),
            "Include HTTP response headers in output",
        )
        .common(),
        FlagSpec::bool_flag(Some("-I"), Some("--head"), "Fetch HTTP headers only"),
        FlagSpec::bool_flag(
            Some("-v"),
            Some("--verbose"),
            "Make operation talkative (show headers & TLS)",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-k"),
            Some("--insecure"),
            "Allow insecure TLS server connections",
        )
        .common(),
        FlagSpec::with_value(
            Some("-u"),
            Some("--user"),
            ArgSpec::required("user:pass", "Server credentials", ValueSource::Freeform),
            "Server user and password",
        ),
        FlagSpec::with_value(
            Some("-A"),
            Some("--user-agent"),
            ArgSpec::required("agent", "User-Agent header", ValueSource::Freeform),
            "Send User-Agent string to server",
        ),
        FlagSpec::with_value(
            Some("-m"),
            Some("--max-time"),
            ArgSpec::required("secs", "Maximum transfer time", ValueSource::Freeform),
            "Maximum seconds allowed for transfer",
        ),
        FlagSpec::with_value(
            None,
            Some("--connect-timeout"),
            ArgSpec::required("secs", "Connection timeout", ValueSource::Freeform),
            "Maximum seconds allowed for connection",
        ),
    ])
    .with_args(&[ArgSpec::required(
        "url",
        "Target URL",
        ValueSource::Freeform,
    )]),
    CommandSpec::new("wget", "Non-interactive network file downloader")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-O"),
                Some("--output-document"),
                FILE_REQ,
                "Write downloaded document to file",
            )
            .common(),
            FlagSpec::with_value(
                Some("-P"),
                Some("--directory-prefix"),
                DIR_REQ,
                "Save files to target directory",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-c"),
                Some("--continue"),
                "Resume partially downloaded file",
            )
            .common(),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Turn off wget output"),
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--recursive"),
                "Turn on recursive retrieving",
            ),
            FlagSpec::bool_flag(
                Some("-nc"),
                Some("--no-clobber"),
                "Skip downloads that would overwrite existing files",
            ),
            FlagSpec::with_value(
                None,
                Some("--header"),
                ArgSpec::required("header", "Custom HTTP header", ValueSource::Freeform),
                "Insert custom HTTP header",
            )
            .repeatable(),
            FlagSpec::long_only(
                "--no-check-certificate",
                "Do not validate server TLS certificate",
            ),
        ])
        .with_args(&[ArgSpec::variadic(
            "url",
            "URL(s) to download",
            true,
            ValueSource::Freeform,
        )]),
    CommandSpec::new("ssh", "OpenSSH secure remote login and tunneling client")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-i"),
                None,
                ArgSpec::required("identity-file", "Private key file", ValueSource::PATH_ANY),
                "Select private key identity file",
            )
            .common(),
            FlagSpec::with_value(
                Some("-p"),
                None,
                ArgSpec::required("port", "Remote SSH port", ValueSource::Freeform),
                "Port to connect to on remote host",
            )
            .common(),
            FlagSpec::with_value(
                Some("-L"),
                None,
                ArgSpec::required(
                    "[bind:]port:host:hostport",
                    "Local port forwarding spec",
                    ValueSource::Freeform,
                ),
                "Forward local port to remote destination",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-R"),
                None,
                ArgSpec::required(
                    "[bind:]port:host:hostport",
                    "Remote port forwarding spec",
                    ValueSource::Freeform,
                ),
                "Forward remote port to local destination",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-D"),
                None,
                ArgSpec::required(
                    "[bind:]port",
                    "Dynamic SOCKS5 proxy port",
                    ValueSource::Freeform,
                ),
                "Dynamic application-level SOCKS port forwarding",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-J"),
                None,
                SSH_HOST_ARG,
                "Connect via intermediate jump/bastion host",
            )
            .common(),
            FlagSpec::short_only(
                "-N",
                "Do not execute a remote command (useful for port forwarding)",
            )
            .common(),
            FlagSpec::short_only(
                "-f",
                "Request ssh to go to background just before command execution",
            ),
            FlagSpec::short_only("-v", "Verbose debug mode (repeat up to -vvv)")
                .common()
                .repeatable(),
            FlagSpec::short_only("-t", "Force pseudo-terminal allocation"),
            FlagSpec::short_only("-T", "Disable pseudo-terminal allocation"),
            FlagSpec::short_only("-A", "Enable SSH authentication agent forwarding"),
            FlagSpec::short_only("-X", "Enable X11 forwarding"),
            FlagSpec::with_value(
                Some("-o"),
                None,
                ArgSpec::required(
                    "option",
                    "SSH config option (Key=Value)",
                    ValueSource::Freeform,
                ),
                "Pass ssh_config option on command line",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-F"),
                None,
                FILE_REQ,
                "Specify alternate ssh_config file",
            ),
            FlagSpec::with_value(
                Some("-l"),
                None,
                ArgSpec::required("login-name", "Remote username", ValueSource::Freeform),
                "Specify user to log in as on remote machine",
            ),
        ])
        .with_args(&[
            SSH_HOST_ARG,
            ArgSpec::variadic(
                "command",
                "Optional remote command to execute",
                false,
                ValueSource::Freeform,
            ),
        ]),
    CommandSpec::new("scp", "OpenSSH secure file copy between hosts")
        .with_flags(&[
            FlagSpec::short_only("-r", "Recursively copy entire directories").common(),
            FlagSpec::with_value(
                Some("-P"),
                None,
                ArgSpec::required("port", "Remote SSH port", ValueSource::Freeform),
                "Port to connect to on remote host",
            )
            .common(),
            FlagSpec::with_value(Some("-i"), None, FILE_REQ, "Private key identity file").common(),
            FlagSpec::short_only("-p", "Preserve modification times, access times, and modes"),
            FlagSpec::short_only("-C", "Enable compression"),
            FlagSpec::short_only("-v", "Verbose mode"),
            FlagSpec::with_value(Some("-J"), None, SSH_HOST_ARG, "Connect through jump host"),
            FlagSpec::with_value(
                Some("-o"),
                None,
                ArgSpec::required("option", "SSH option", ValueSource::Freeform),
                "Pass ssh_config option",
            )
            .repeatable(),
        ])
        .with_args(&[
            ArgSpec::required(
                "source",
                "Local path or user@host:path",
                ValueSource::AnyOf(SCP_TARGET_SOURCES),
            ),
            ArgSpec::required(
                "target",
                "Destination path or user@host:path",
                ValueSource::AnyOf(SCP_TARGET_SOURCES),
            ),
        ]),
    CommandSpec::new("sftp", "Interactive OpenSSH SFTP file transfer client")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-P"),
                None,
                ArgSpec::required("port", "Remote SSH port", ValueSource::Freeform),
                "Port to connect to",
            )
            .common(),
            FlagSpec::with_value(Some("-i"), None, FILE_REQ, "Private key identity file").common(),
            FlagSpec::with_value(Some("-b"), None, FILE_REQ, "Read commands from batch file"),
            FlagSpec::short_only("-r", "Recursively copy entire directories"),
            FlagSpec::short_only("-v", "Verbose mode"),
        ])
        .with_args(&[SSH_HOST_ARG]),
    CommandSpec::new(
        "rsync",
        "Fast, versatile remote and local file synchronization",
    )
    .with_flags(&[
        FlagSpec::short_only("-avzP", "Archive, verbose, compress, partial + progress").common(),
        FlagSpec::short_only("-avz", "Archive, verbose, and compress").common(),
        FlagSpec::bool_flag(
            Some("-a"),
            Some("--archive"),
            "Archive mode (recursive + preserve metadata)",
        )
        .common(),
        FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Increase verbosity").common(),
        FlagSpec::bool_flag(
            Some("-z"),
            Some("--compress"),
            "Compress file data during transfer",
        )
        .common(),
        FlagSpec::short_only("-P", "Combine --partial and --progress").common(),
        FlagSpec::bool_flag(
            Some("-n"),
            Some("--dry-run"),
            "Perform a trial run with no changes made",
        )
        .common(),
        FlagSpec::long_only(
            "--delete",
            "Delete extraneous files from destination directory",
        ),
        FlagSpec::long_only("--progress", "Show progress during transfer"),
        FlagSpec::with_value(
            None,
            Some("--exclude"),
            ArgSpec::required("pattern", "Exclude pattern", ValueSource::Freeform),
            "Exclude files matching pattern",
        )
        .repeatable(),
        FlagSpec::with_value(
            None,
            Some("--include"),
            ArgSpec::required("pattern", "Include pattern", ValueSource::Freeform),
            "Don't exclude files matching pattern",
        )
        .repeatable(),
        FlagSpec::with_value(
            Some("-e"),
            Some("--rsh"),
            ArgSpec::required(
                "cmd",
                "Remote shell command (e.g. 'ssh -p 2222')",
                ValueSource::Freeform,
            ),
            "Specify remote shell to use",
        ),
        FlagSpec::bool_flag(
            Some("-h"),
            Some("--human-readable"),
            "Output numbers in human-readable format",
        ),
    ])
    .with_args(&[
        ArgSpec::required(
            "source",
            "Source path or host:path",
            ValueSource::AnyOf(RSYNC_TARGET_SOURCES),
        ),
        ArgSpec::required(
            "dest",
            "Destination path or host:path",
            ValueSource::AnyOf(RSYNC_TARGET_SOURCES),
        ),
    ]),
    CommandSpec::new("dig", "DNS lookup utility")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::short_only("+short", "Provide terse answer output only").common(),
            FlagSpec::short_only("+trace", "Trace delegation path from root nameservers"),
            FlagSpec::with_value(
                Some("-t"),
                None,
                ArgSpec::required(
                    "type",
                    "DNS record type",
                    ValueSource::Enum(DNS_RECORD_ENUM),
                ),
                "Specify query record type",
            )
            .common(),
            FlagSpec::with_value(
                Some("-x"),
                None,
                ArgSpec::required("ip", "IP address for reverse lookup", ValueSource::Freeform),
                "Reverse DNS lookup",
            ),
            FlagSpec::with_value(
                Some("-p"),
                None,
                ArgSpec::required("port", "DNS server port", ValueSource::Freeform),
                "Non-standard DNS port",
            ),
            FlagSpec::short_only("-4", "Use IPv4 query transport only"),
            FlagSpec::short_only("-6", "Use IPv6 query transport only"),
        ])
        .with_args(&[
            ArgSpec::optional("domain", "Domain name to query", ValueSource::Freeform),
            ArgSpec::optional(
                "type",
                "DNS record type",
                ValueSource::Enum(DNS_RECORD_ENUM),
            ),
        ]),
    CommandSpec::new("ping", "Send ICMP ECHO_REQUEST packets to network hosts")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-c"),
                None,
                ArgSpec::required("count", "Packet count", ValueSource::Freeform),
                "Stop after sending count packets (Unix)",
            )
            .common(),
            FlagSpec::with_value(
                Some("-n"),
                None,
                ArgSpec::required("count", "Packet count", ValueSource::Freeform),
                "Number of echo requests to send (Windows)",
            ),
            FlagSpec::with_value(
                Some("-i"),
                None,
                ArgSpec::required("secs", "Interval between packets", ValueSource::Freeform),
                "Wait interval seconds between packets",
            ),
            FlagSpec::with_value(
                Some("-W"),
                None,
                ArgSpec::required("timeout", "Reply timeout", ValueSource::Freeform),
                "Time to wait for a response",
            ),
            FlagSpec::short_only("-4", "Force IPv4"),
            FlagSpec::short_only("-6", "Force IPv6"),
        ])
        .with_args(&[ArgSpec::required(
            "host",
            "Target hostname or IP address",
            ValueSource::AnyOf(PING_HOST_SOURCES),
        )]),
    CommandSpec::new(
        "nc",
        "Netcat — arbitrary TCP and UDP connections and listens",
    )
    .with_platform(POSIX_OR_FISH)
    .with_aliases(&["ncat", "netcat"])
    .with_flags(&[
        FlagSpec::short_only(
            "-zv",
            "Scan listening daemons verbosely without sending data",
        )
        .common(),
        FlagSpec::short_only("-z", "Zero-I/O mode (port scanning)").common(),
        FlagSpec::short_only("-v", "Verbose output").common(),
        FlagSpec::short_only("-l", "Listen mode for inbound connections").common(),
        FlagSpec::short_only("-u", "Use UDP instead of TCP"),
        FlagSpec::with_value(
            Some("-p"),
            None,
            ArgSpec::required("port", "Local source port", ValueSource::Freeform),
            "Specify source port",
        ),
        FlagSpec::with_value(
            Some("-w"),
            None,
            ArgSpec::required("secs", "Connection timeout", ValueSource::Freeform),
            "Timeout for connects and final net reads",
        ),
        FlagSpec::short_only("-k", "Keep listening after client disconnects"),
    ])
    .with_args(&[
        ArgSpec::optional("host", "Target hostname or IP", ValueSource::Freeform),
        ArgSpec::optional("port", "Target port or range", ValueSource::Freeform),
    ]),
    CommandSpec::new("jq", "Lightweight and flexible command-line JSON processor")
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--raw-output"),
                "Output raw strings without JSON quotes",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-c"),
                Some("--compact-output"),
                "Compact output onto one line per object",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-e"),
                Some("--exit-status"),
                "Set exit status based on output value",
            ),
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--slurp"),
                "Read entire input stream into a single array",
            ),
            FlagSpec::bool_flag(
                Some("-S"),
                Some("--sort-keys"),
                "Sort object keys alphabetically",
            ),
            FlagSpec::bool_flag(
                Some("-R"),
                Some("--raw-input"),
                "Read each line as a raw string",
            ),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--null-input"),
                "Don't read any input; run filter with null",
            ),
            FlagSpec::with_value(
                Some("-f"),
                Some("--from-file"),
                FILE_REQ,
                "Read jq filter from file",
            ),
            FlagSpec::with_value(
                None,
                Some("--arg"),
                ArgSpec::required("name", "Variable name", ValueSource::Freeform),
                "Bind string variable $name",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--argjson"),
                ArgSpec::required("name", "Variable name", ValueSource::Freeform),
                "Bind JSON variable $name",
            )
            .repeatable(),
        ])
        .with_args(&[
            ArgSpec::required(
                "filter",
                "jq filter expression (e.g. '.items[]')",
                ValueSource::Freeform,
            ),
            FILES_OPT,
        ]),
    CommandSpec::new("sort", "Sort lines of text files")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--numeric-sort"),
                "Compare according to string numerical value",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-h"),
                Some("--human-numeric-sort"),
                "Compare human-readable numbers (2K, 1G)",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--reverse"),
                "Reverse result of comparisons",
            )
            .common(),
            FlagSpec::bool_flag(Some("-u"), Some("--unique"), "Output only unique lines").common(),
            FlagSpec::with_value(
                Some("-k"),
                Some("--key"),
                ArgSpec::required("keydef", "Sort key field spec", ValueSource::Freeform),
                "Sort via a key column",
            )
            .common(),
            FlagSpec::with_value(
                Some("-t"),
                Some("--field-separator"),
                ArgSpec::required("sep", "Column separator", ValueSource::Freeform),
                "Use sep as field delimiter",
            ),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--ignore-case"),
                "Fold lower case to upper case",
            ),
            FlagSpec::bool_flag(
                Some("-V"),
                Some("--version-sort"),
                "Natural sort of version numbers",
            ),
            FlagSpec::with_value(
                Some("-o"),
                Some("--output"),
                FILE_REQ,
                "Write sorted result to file",
            ),
        ])
        .with_args(&[FILES_OPT]),
    CommandSpec::new("uniq", "Report or omit adjacent repeated lines")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-c"),
                Some("--count"),
                "Prefix lines by number of occurrences",
            )
            .common(),
            FlagSpec::bool_flag(Some("-d"), Some("--repeated"), "Only print duplicate lines")
                .common(),
            FlagSpec::bool_flag(Some("-u"), Some("--unique"), "Only print unique lines"),
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--ignore-case"),
                "Ignore differences in case",
            ),
        ])
        .with_args(&[
            ArgSpec::optional("input", "Input file", ValueSource::PATH_ANY),
            ArgSpec::optional("output", "Output file", ValueSource::PATH_ANY),
        ]),
    CommandSpec::new("wc", "Print newline, word, and byte counts for files")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(Some("-l"), Some("--lines"), "Print newline counts").common(),
            FlagSpec::bool_flag(Some("-w"), Some("--words"), "Print word counts").common(),
            FlagSpec::bool_flag(Some("-c"), Some("--bytes"), "Print byte counts"),
            FlagSpec::bool_flag(Some("-m"), Some("--chars"), "Print character counts"),
            FlagSpec::bool_flag(
                Some("-L"),
                Some("--max-line-length"),
                "Print maximum display width",
            ),
        ])
        .with_args(&[FILES_OPT]),
    CommandSpec::new("diff", "Compare files line by line")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(Some("-u"), Some("--unified"), "Output unified diff context")
                .common(),
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--recursive"),
                "Recursively compare subdirectories",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-N"),
                Some("--new-file"),
                "Treat absent files as empty",
            ),
            FlagSpec::bool_flag(
                Some("-q"),
                Some("--brief"),
                "Report only whether files differ",
            ),
            FlagSpec::bool_flag(
                Some("-w"),
                Some("--ignore-all-space"),
                "Ignore all white space",
            ),
            FlagSpec::bool_flag(Some("-i"), Some("--ignore-case"), "Ignore case differences"),
            FlagSpec::bool_flag(Some("-y"), Some("--side-by-side"), "Output in two columns"),
            FlagSpec::with_value(
                None,
                Some("--color"),
                ArgSpec::required("when", "Color mode", ValueSource::Enum(COLOR_AUTO_ENUM)),
                "Colorize diff output",
            ),
        ])
        .with_args(&[PATH_REQ, PATH_REQ]),
    CommandSpec::new("man", "Display system reference manual pages")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-k"),
                Some("--apropos"),
                "Search short manual descriptions",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--whatis"),
                "Display one-line manual page description",
            ),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Display all matching manual pages",
            ),
            FlagSpec::bool_flag(
                Some("-w"),
                Some("--where"),
                "Print physical path of man page",
            ),
        ])
        .with_args(&[ArgSpec::required(
            "page",
            "Command or manual page name",
            ValueSource::Dynamic(DynamicProviderKind::ShellCommands),
        )]),
    CommandSpec::new("sudo", "Execute a command as another user (typically root)")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::with_value(
                Some("-u"),
                Some("--user"),
                ArgSpec::required("user", "Target username", ValueSource::Freeform),
                "Run command as specified user",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--login"),
                "Run login shell as target user",
            )
            .common(),
            FlagSpec::bool_flag(Some("-s"), Some("--shell"), "Run shell as target user"),
            FlagSpec::bool_flag(
                Some("-E"),
                Some("--preserve-env"),
                "Preserve current user's environment variables",
            ),
            FlagSpec::bool_flag(
                Some("-k"),
                Some("--reset-timestamp"),
                "Invalidate cached sudo credentials",
            ),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--validate"),
                "Update user's cached credentials",
            ),
            FlagSpec::bool_flag(
                Some("-l"),
                Some("--list"),
                "List allowed commands for invoking user",
            ),
            FlagSpec::with_value(
                Some("-D"),
                Some("--chdir"),
                DIR_REQ,
                "Change working directory before running command",
            ),
        ])
        .with_args(&[SHELL_CMD_OPT]),
    CommandSpec::new(
        "doas",
        "Execute a command as another user (OpenBSD/minimal alternative to sudo)",
    )
    .with_platform(PlatformFilter::UNIX)
    .with_flags(&[
        FlagSpec::with_value(
            Some("-u"),
            None,
            ArgSpec::required("user", "Target username", ValueSource::Freeform),
            "Execute command as user",
        )
        .common(),
        FlagSpec::short_only("-n", "Non-interactive mode; fail if password is required"),
        FlagSpec::short_only("-s", "Execute shell from SHELL or /etc/passwd"),
        FlagSpec::with_value(
            Some("-C"),
            None,
            FILE_REQ,
            "Parse and check config file without executing",
        ),
    ])
    .with_args(&[SHELL_CMD_REQ]),
    CommandSpec::new("env", "Run a program in a modified environment")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--ignore-environment"),
                "Start with an empty environment",
            )
            .common(),
            FlagSpec::with_value(
                Some("-u"),
                Some("--unset"),
                ArgSpec::required(
                    "var",
                    "Environment variable to unset",
                    ValueSource::Dynamic(DynamicProviderKind::EnvVars),
                ),
                "Remove variable from the environment",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-C"),
                Some("--chdir"),
                DIR_REQ,
                "Change working directory before running",
            ),
            FlagSpec::bool_flag(
                Some("-0"),
                Some("--null"),
                "End each output line with NUL instead of newline",
            ),
        ])
        .with_args(&[SHELL_CMD_OPT]),
    CommandSpec::new(
        "watch",
        "Execute a program periodically, showing output fullscreen",
    )
    .with_platform(POSIX_OR_FISH)
    .with_flags(&[
        FlagSpec::with_value(
            Some("-n"),
            Some("--interval"),
            ArgSpec::required("secs", "Refresh interval in seconds", ValueSource::Freeform),
            "Specify update interval",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-d"),
            Some("--differences"),
            "Highlight changes between successive updates",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-c"),
            Some("--color"),
            "Interpret ANSI color sequences",
        )
        .common(),
        FlagSpec::bool_flag(
            Some("-t"),
            Some("--no-title"),
            "Turn off header showing interval and command",
        ),
        FlagSpec::bool_flag(
            Some("-e"),
            Some("--errexit"),
            "Freeze updates on command error",
        ),
        FlagSpec::bool_flag(Some("-g"), Some("--chgexit"), "Exit when output changes"),
    ])
    .with_args(&[SHELL_CMD_REQ]),
    CommandSpec::new("tree", "List contents of directories in a tree-like format")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-L"),
                None,
                ArgSpec::required("level", "Max display depth", ValueSource::Freeform),
                "Descend only level directories deep",
            )
            .common(),
            FlagSpec::short_only("-a", "Include hidden files").common(),
            FlagSpec::short_only("-d", "List directories only").common(),
            FlagSpec::with_value(
                Some("-I"),
                None,
                ArgSpec::required("pattern", "Ignore glob pattern", ValueSource::Freeform),
                "Do not list files matching pattern",
            ),
            FlagSpec::long_only("--gitignore", "Filter entries using .gitignore rules"),
            FlagSpec::long_only("--dirsfirst", "List directories before files"),
            FlagSpec::short_only("-h", "Print human-readable file sizes"),
            FlagSpec::short_only("-C", "Turn colorization on always"),
        ])
        .with_args(&[DIRS_OPT]),
    CommandSpec::new(
        "bat",
        "A cat clone with syntax highlighting and Git integration",
    )
    .with_aliases(&["batcat"])
    .with_flags(&[
        FlagSpec::bool_flag(
            Some("-p"),
            Some("--plain"),
            "Only show plain style without decorations",
        )
        .common(),
        FlagSpec::bool_flag(Some("-n"), Some("--number"), "Only show line numbers"),
        FlagSpec::with_value(
            Some("-l"),
            Some("--language"),
            ArgSpec::required("lang", "Syntax language", ValueSource::Freeform),
            "Explicitly set language for syntax highlighting",
        ),
        FlagSpec::with_value(
            None,
            Some("--paging"),
            ArgSpec::required("when", "Paging mode", ValueSource::Enum(BAT_PAGING_ENUM)),
            "Specify when to use the pager",
        ),
        FlagSpec::with_value(
            Some("-r"),
            Some("--line-range"),
            ArgSpec::required("m:n", "Line range", ValueSource::Freeform),
            "Only print lines from M to N",
        ),
    ])
    .with_args(&[FILES_OPT]),
    CommandSpec::new(
        "eza",
        "Modern, maintained replacement for ls with Git & icon support",
    )
    .with_aliases(&["exa"])
    .with_flags(&[
        FlagSpec::bool_flag(
            Some("-l"),
            Some("--long"),
            "Display extended file metadata table",
        )
        .common(),
        FlagSpec::bool_flag(Some("-a"), Some("--all"), "Show hidden and dot files").common(),
        FlagSpec::long_only("--icons", "Display file type icons").common(),
        FlagSpec::long_only("--git", "List each file's Git status").common(),
        FlagSpec::bool_flag(
            Some("-T"),
            Some("--tree"),
            "Recurse into directories as a tree",
        ),
        FlagSpec::with_value(
            Some("-L"),
            Some("--level"),
            ArgSpec::required("depth", "Max recursion depth", ValueSource::Freeform),
            "Limit depth of recursion",
        ),
        FlagSpec::long_only("--group-directories-first", "List directories before files"),
        FlagSpec::with_value(
            Some("-s"),
            Some("--sort"),
            ArgSpec::required("field", "Sort field", ValueSource::Enum(EZA_SORT_ENUM)),
            "Field to sort by",
        ),
    ])
    .with_args(&[PATHS_OPT]),
    CommandSpec::new(
        "ffmpeg",
        "Audio and video converter, streamer, and processor",
    )
    .with_flags(&[
        FlagSpec::with_value(Some("-i"), None, FILE_REQ, "Input media file or stream")
            .common()
            .repeatable(),
        FlagSpec::with_value(
            Some("-c:v"),
            None,
            ArgSpec::required(
                "codec",
                "Video codec (e.g. libx264, copy)",
                ValueSource::Freeform,
            ),
            "Set video codec",
        ),
        FlagSpec::with_value(
            Some("-c:a"),
            None,
            ArgSpec::required(
                "codec",
                "Audio codec (e.g. aac, copy)",
                ValueSource::Freeform,
            ),
            "Set audio codec",
        ),
        FlagSpec::with_value(
            Some("-c"),
            None,
            ArgSpec::required("codec", "Stream codec", ValueSource::Freeform),
            "Set codec for all streams",
        ),
        FlagSpec::with_value(
            Some("-ss"),
            None,
            ArgSpec::required(
                "time",
                "Start timestamp (e.g. 00:01:30)",
                ValueSource::Freeform,
            ),
            "Seek to start timestamp",
        ),
        FlagSpec::with_value(
            Some("-t"),
            None,
            ArgSpec::required("duration", "Clip duration", ValueSource::Freeform),
            "Limit duration of output",
        ),
        FlagSpec::with_value(
            Some("-vf"),
            None,
            ArgSpec::required(
                "filtergraph",
                "Video filter expression",
                ValueSource::Freeform,
            ),
            "Apply video filtergraph",
        ),
        FlagSpec::short_only("-y", "Overwrite output files without asking")
            .common()
            .conflicts_with(&["-n"]),
        FlagSpec::short_only("-n", "Never overwrite output files").conflicts_with(&["-y"]),
        FlagSpec::with_value(
            Some("-loglevel"),
            None,
            ArgSpec::required(
                "level",
                "Log verbosity",
                ValueSource::Enum(FFMPEG_LOGLEVEL_ENUM),
            ),
            "Set logging level",
        ),
    ])
    .with_args(&[ArgSpec::optional(
        "output",
        "Output media file path",
        ValueSource::PATH_ANY,
    )]),
    CommandSpec::new("echo", "Display a line of text or variable values")
        .with_platform(POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::short_only("-n", "Do not output trailing newline").common(),
            FlagSpec::short_only("-e", "Enable interpretation of backslash escapes").common(),
            FlagSpec::short_only("-E", "Disable interpretation of backslash escapes"),
        ])
        .with_args(&[ArgSpec::variadic(
            "text",
            "Text arguments",
            false,
            ValueSource::Freeform,
        )]),
];
