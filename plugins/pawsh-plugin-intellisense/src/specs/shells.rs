//! Shell builtins and dialect-native commands (`POSIX`/`Fish`, `PowerShell`, and `CMD`).
//!
//! Each entry is strictly scoped by [`ShellMask`] / [`PlatformFilter`] so POSIX builtins,
//! PowerShell cmdlets, and Windows CMD commands never cross-contaminate across shells.

use crate::specs::POSIX_OR_FISH;
use crate::types::{
    ArgSpec, CommandSpec, DynamicProviderKind, EnumValue, FlagSpec, PlatformFilter, ValueSource,
};

// ---------------------------------------------------------------------------
// Shared Argument Specs & Enums
// ---------------------------------------------------------------------------

const DIR_OPT: ArgSpec = ArgSpec::optional("dir", "Target directory", ValueSource::PATH_DIRS);
const DIRS_REQ: ArgSpec =
    ArgSpec::variadic("dir", "Directory path(s)", true, ValueSource::PATH_DIRS);
const PATH_OPT: ArgSpec =
    ArgSpec::optional("path", "File or directory path", ValueSource::PATH_ANY);
const PATH_REQ: ArgSpec =
    ArgSpec::required("path", "File or directory path", ValueSource::PATH_ANY);
const PATHS_OPT: ArgSpec = ArgSpec::variadic(
    "path",
    "File or directory path(s)",
    false,
    ValueSource::PATH_ANY,
);
const PATHS_REQ: ArgSpec = ArgSpec::variadic(
    "path",
    "File or directory path(s)",
    true,
    ValueSource::PATH_ANY,
);
const ENV_VAR_ARG: ArgSpec = ArgSpec::variadic(
    "var",
    "Environment variable name",
    false,
    ValueSource::Dynamic(DynamicProviderKind::EnvVars),
);
const SHELL_CMD_OPT: ArgSpec = ArgSpec::optional(
    "command",
    "Command, builtin, or executable name",
    ValueSource::Dynamic(DynamicProviderKind::ShellCommands),
);
const SHELL_CMDS_REQ: ArgSpec = ArgSpec::variadic(
    "command",
    "Command, builtin, or executable name(s)",
    true,
    ValueSource::Dynamic(DynamicProviderKind::ShellCommands),
);

const SET_OPT_ENUM: &[EnumValue] = &[
    EnumValue::new(
        "pipefail",
        "Pipeline returns rightmost non-zero exit status",
    ),
    EnumValue::new("errexit", "Exit immediately on command failure (-e)"),
    EnumValue::new("nounset", "Treat unset variables as an error (-u)"),
    EnumValue::new("xtrace", "Print each command before executing (-x)"),
    EnumValue::new("vi", "Use vi-style line editing"),
    EnumValue::new("emacs", "Use emacs-style line editing"),
    EnumValue::new("noclobber", "Prevent '>' from overwriting existing files"),
];

const UMASK_ENUM: &[EnumValue] = &[
    EnumValue::new("0022", "Standard default (dirs 755, files 644)"),
    EnumValue::new("0027", "Group-readable only (dirs 750, files 640)"),
    EnumValue::new("0077", "Private owner-only (dirs 700, files 600)"),
    EnumValue::new("0002", "Shared group-writable (dirs 775, files 664)"),
];

const PS_ENCODING_ENUM: &[EnumValue] = &[
    EnumValue::new("utf8", "UTF-8 encoding"),
    EnumValue::new("utf8NoBOM", "UTF-8 without byte order mark"),
    EnumValue::new("ascii", "7-bit ASCII encoding"),
    EnumValue::new("unicode", "UTF-16 little-endian encoding"),
    EnumValue::new("default", "System default encoding"),
];

const PS_CMD_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("All", "All command types"),
    EnumValue::new("Cmdlet", "PowerShell cmdlets"),
    EnumValue::new("Function", "PowerShell functions"),
    EnumValue::new("Alias", "Command aliases"),
    EnumValue::new("Application", "External executables on PATH"),
];

const PS_ITEM_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("File", "Create a new empty file"),
    EnumValue::new("Directory", "Create a new directory"),
    EnumValue::new("SymbolicLink", "Create a symbolic link"),
    EnumValue::new("Junction", "Create a directory junction"),
    EnumValue::new("HardLink", "Create a hard link"),
];

const PS_PATH_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("Any", "Match either file or directory"),
    EnumValue::new("Container", "Match directory/container only"),
    EnumValue::new("Leaf", "Match file/leaf only"),
];

const PS_HTTP_METHOD_ENUM: &[EnumValue] = &[
    EnumValue::new("Get", "HTTP GET request"),
    EnumValue::new("Post", "HTTP POST request"),
    EnumValue::new("Put", "HTTP PUT request"),
    EnumValue::new("Patch", "HTTP PATCH request"),
    EnumValue::new("Delete", "HTTP DELETE request"),
    EnumValue::new("Head", "HTTP HEAD request"),
    EnumValue::new("Options", "HTTP OPTIONS request"),
];

// ---------------------------------------------------------------------------
// Exported Shell Builtins & Native Cmdlets Catalog
// ---------------------------------------------------------------------------

pub static SPECS: &[CommandSpec] = &[
    // -----------------------------------------------------------------------
    // POSIX / Fish Shell Builtins
    // -----------------------------------------------------------------------
    CommandSpec::builtin("cd", "Change active working directory", POSIX_OR_FISH)
        .with_flags(&[
            FlagSpec::short_only("-L", "Follow symbolic links (logical path)")
                .conflicts_with(&["-P"]),
            FlagSpec::short_only("-P", "Use physical directory structure").conflicts_with(&["-L"]),
        ])
        .with_args(&[DIR_OPT]),
    CommandSpec::builtin(
        "pushd",
        "Push directory onto stack and change to it",
        POSIX_OR_FISH,
    )
    .with_flags(&[FlagSpec::short_only(
        "-n",
        "Suppress directory change; only rotate stack",
    )])
    .with_args(&[DIR_OPT]),
    CommandSpec::builtin(
        "popd",
        "Pop top directory from stack and return to it",
        POSIX_OR_FISH,
    )
    .with_flags(&[FlagSpec::short_only(
        "-n",
        "Suppress directory change; only pop stack",
    )]),
    CommandSpec::builtin(
        "export",
        "Set or export environment variables",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-p", "Print all exported variables").common(),
        FlagSpec::short_only("-n", "Remove export property from variables"),
        FlagSpec::short_only("-f", "Refer to shell functions"),
    ])
    .with_args(&[ENV_VAR_ARG]),
    CommandSpec::builtin(
        "unset",
        "Remove shell variables or functions",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-v", "Unset variables (default)").conflicts_with(&["-f"]),
        FlagSpec::short_only("-f", "Unset shell functions").conflicts_with(&["-v"]),
    ])
    .with_args(&[ENV_VAR_ARG]),
    CommandSpec::builtin("alias", "Define or display command aliases", POSIX_OR_FISH)
        .with_flags(&[FlagSpec::short_only(
            "-p",
            "Print all defined aliases in reusable form",
        )])
        .with_args(&[ArgSpec::optional(
            "name=value",
            "Alias definition",
            ValueSource::Freeform,
        )]),
    CommandSpec::builtin("unalias", "Remove defined command aliases", POSIX_OR_FISH)
        .with_flags(&[FlagSpec::short_only("-a", "Remove all alias definitions").common()])
        .with_args(&[ArgSpec::variadic(
            "name",
            "Alias name(s) to remove",
            false,
            ValueSource::Freeform,
        )]),
    CommandSpec::builtin(
        "source",
        "Execute commands from a script in the current shell",
        POSIX_OR_FISH,
    )
    .with_aliases(&["."])
    .with_args(&[ArgSpec::required(
        "script",
        "Shell script file to source",
        ValueSource::PATH_ANY,
    )]),
    CommandSpec::builtin(
        "exec",
        "Replace current shell process with a command",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-c", "Execute command with an empty environment"),
        FlagSpec::short_only("-l", "Place a dash at the beginning of argv[0]"),
        FlagSpec::with_value(
            Some("-a"),
            None,
            ArgSpec::required("name", "Custom argv[0] name", ValueSource::Freeform),
            "Pass name as zeroth argument",
        ),
    ])
    .with_args(&[SHELL_CMD_OPT]),
    CommandSpec::builtin(
        "type",
        "Display how a command name would be interpreted",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-a", "Display all locations containing an executable").common(),
        FlagSpec::short_only("-t", "Output single word type (alias, builtin, file, ...)"),
        FlagSpec::short_only("-p", "Return disk file path if external command"),
        FlagSpec::short_only("-P", "Force PATH search for each name"),
    ])
    .with_args(&[SHELL_CMDS_REQ]),
    CommandSpec::builtin("which", "Locate a command in PATH", POSIX_OR_FISH)
        .with_flags(&[FlagSpec::short_only("-a", "Print all matching pathnames").common()])
        .with_args(&[SHELL_CMDS_REQ]),
    CommandSpec::builtin(
        "jobs",
        "List active background and stopped jobs",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-l", "List process IDs alongside job info").common(),
        FlagSpec::short_only("-p", "List only process IDs"),
        FlagSpec::short_only("-r", "Restrict output to running jobs"),
        FlagSpec::short_only("-s", "Restrict output to stopped jobs"),
    ]),
    CommandSpec::builtin(
        "fg",
        "Resume a background or stopped job in the foreground",
        POSIX_OR_FISH,
    )
    .with_args(&[ArgSpec::optional(
        "job-spec",
        "Job identifier (e.g. %1)",
        ValueSource::Freeform,
    )]),
    CommandSpec::builtin(
        "bg",
        "Resume a stopped job in the background",
        POSIX_OR_FISH,
    )
    .with_args(&[ArgSpec::optional(
        "job-spec",
        "Job identifier (e.g. %1)",
        ValueSource::Freeform,
    )]),
    CommandSpec::builtin(
        "history",
        "Display or manipulate command history",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-c", "Clear the history list"),
        FlagSpec::with_value(
            Some("-d"),
            None,
            ArgSpec::required("offset", "History entry number", ValueSource::Freeform),
            "Delete history entry at offset",
        ),
        FlagSpec::short_only("-w", "Write current history to history file"),
        FlagSpec::short_only("-r", "Read history file and append to list"),
        FlagSpec::short_only("-a", "Append new history lines to history file"),
    ]),
    CommandSpec::builtin(
        "set",
        "Set or unset shell options and positional parameters",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-e", "Exit immediately if a command exits non-zero").common(),
        FlagSpec::short_only("-u", "Treat unset variables as errors").common(),
        FlagSpec::short_only("-x", "Print commands and arguments as executed").common(),
        FlagSpec::with_value(
            Some("-o"),
            None,
            ArgSpec::required(
                "option",
                "Named shell option",
                ValueSource::Enum(SET_OPT_ENUM),
            ),
            "Enable named shell option",
        )
        .common()
        .repeatable(),
    ]),
    CommandSpec::builtin(
        "umask",
        "Display or set default file creation permission mask",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-S", "Print symbolic permission mask").common(),
        FlagSpec::short_only("-p", "Output in reusable form"),
    ])
    .with_args(&[ArgSpec::optional(
        "mask",
        "Octal or symbolic mask",
        ValueSource::Enum(UMASK_ENUM),
    )]),
    CommandSpec::builtin(
        "ulimit",
        "Display or set user process resource limits",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-a", "Report all current resource limits").common(),
        FlagSpec::short_only("-n", "Maximum number of open file descriptors").common(),
        FlagSpec::short_only("-u", "Maximum number of user processes"),
        FlagSpec::short_only("-c", "Maximum size of core dump files"),
        FlagSpec::short_only("-s", "Maximum stack size"),
        FlagSpec::short_only("-H", "Use hard limit").conflicts_with(&["-S"]),
        FlagSpec::short_only("-S", "Use soft limit").conflicts_with(&["-H"]),
    ]),
    CommandSpec::builtin(
        "read",
        "Read a line from standard input into shell variables",
        POSIX_OR_FISH,
    )
    .with_flags(&[
        FlagSpec::short_only("-r", "Do not allow backslashes to escape characters").common(),
        FlagSpec::with_value(
            Some("-p"),
            None,
            ArgSpec::required("prompt", "Prompt string", ValueSource::Freeform),
            "Output prompt without trailing newline",
        )
        .common(),
        FlagSpec::short_only("-s", "Silent mode (do not echo input)"),
        FlagSpec::with_value(
            Some("-n"),
            None,
            ArgSpec::required("nchars", "Character count", ValueSource::Freeform),
            "Return after reading nchars characters",
        ),
        FlagSpec::with_value(
            Some("-t"),
            None,
            ArgSpec::required("timeout", "Timeout in seconds", ValueSource::Freeform),
            "Time out and return failure after timeout seconds",
        ),
        FlagSpec::with_value(
            Some("-d"),
            None,
            ArgSpec::required("delim", "Delimiter character", ValueSource::Freeform),
            "Terminate input line at delim instead of newline",
        ),
    ])
    .with_args(&[ArgSpec::variadic(
        "name",
        "Variable name(s)",
        false,
        ValueSource::Freeform,
    )]),
    // -----------------------------------------------------------------------
    // PowerShell Cmdlets (`PlatformFilter::POWERSHELL`)
    // -----------------------------------------------------------------------
    CommandSpec::builtin(
        "Set-Location",
        "Change current working location",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["sl", "chdir", "cd"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Path"),
            None,
            ArgSpec::required("dir", "Target directory path", ValueSource::PATH_DIRS),
            "Specify destination directory path",
        )
        .common(),
        FlagSpec::with_value(
            Some("-LiteralPath"),
            None,
            ArgSpec::required("dir", "Literal directory path", ValueSource::PATH_DIRS),
            "Specify literal path without wildcard expansion",
        ),
        FlagSpec::short_only("-PassThru", "Return the new PathInfo object"),
        FlagSpec::with_value(
            Some("-StackName"),
            None,
            ArgSpec::required("name", "Location stack name", ValueSource::Freeform),
            "Switch to named location stack",
        ),
    ])
    .with_args(&[DIR_OPT]),
    CommandSpec::builtin(
        "Push-Location",
        "Push current location onto stack and change to a new location",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["pushd"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Path"),
            None,
            ArgSpec::required("dir", "Target directory path", ValueSource::PATH_DIRS),
            "Specify destination directory path",
        )
        .common(),
        FlagSpec::with_value(
            Some("-LiteralPath"),
            None,
            ArgSpec::required("dir", "Literal directory path", ValueSource::PATH_DIRS),
            "Specify literal path without wildcard expansion",
        ),
        FlagSpec::short_only("-PassThru", "Return the new PathInfo object"),
        FlagSpec::with_value(
            Some("-StackName"),
            None,
            ArgSpec::required("name", "Location stack name", ValueSource::Freeform),
            "Push location onto named stack",
        ),
    ])
    .with_args(&[DIR_OPT]),
    CommandSpec::builtin(
        "Pop-Location",
        "Change current location to the most recently pushed location",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["popd"])
    .with_flags(&[
        FlagSpec::short_only("-PassThru", "Return the restored PathInfo object"),
        FlagSpec::with_value(
            Some("-StackName"),
            None,
            ArgSpec::required("name", "Location stack name", ValueSource::Freeform),
            "Pop location from named stack",
        ),
    ]),
    CommandSpec::builtin(
        "mkdir",
        "Create one or more directories (PowerShell wrapper around New-Item)",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["md"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, DIRS_REQ, "Directory path(s) to create").common(),
        FlagSpec::short_only("-Force", "Create parent directories or overwrite existing").common(),
    ])
    .with_args(&[DIRS_REQ]),
    CommandSpec::builtin(
        "Get-ChildItem",
        "List items and child items in one or more locations",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["gci", "ls", "dir"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "Path to list"),
        FlagSpec::with_value(
            Some("-Filter"),
            None,
            ArgSpec::required("glob", "Provider filter pattern", ValueSource::Freeform),
            "Filter items at the filesystem provider level",
        )
        .common(),
        FlagSpec::short_only("-Recurse", "List items recursively").common(),
        FlagSpec::short_only("-Force", "Include hidden and system items").common(),
        FlagSpec::short_only("-Directory", "List directories only")
            .common()
            .conflicts_with(&["-File"]),
        FlagSpec::short_only("-File", "List files only").conflicts_with(&["-Directory"]),
        FlagSpec::with_value(
            Some("-Depth"),
            None,
            ArgSpec::required("n", "Maximum recursion depth", ValueSource::Freeform),
            "Limit recursion depth",
        ),
        FlagSpec::short_only("-Name", "Return only item names"),
        FlagSpec::short_only("-Hidden", "Return only hidden items"),
    ])
    .with_args(&[PATHS_OPT]),
    CommandSpec::builtin(
        "Get-Content",
        "Read the contents of a file or item",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["gc", "cat"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "File path to read"),
        FlagSpec::with_value(
            Some("-TotalCount"),
            Some("-Head"),
            ArgSpec::required("n", "Number of lines from top", ValueSource::Freeform),
            "Read first N lines",
        ),
        FlagSpec::with_value(
            Some("-Tail"),
            None,
            ArgSpec::required("n", "Number of lines from end", ValueSource::Freeform),
            "Read last N lines",
        )
        .common(),
        FlagSpec::short_only("-Wait", "Keep file open and stream new lines").common(),
        FlagSpec::short_only("-Raw", "Read file as a single string").common(),
        FlagSpec::with_value(
            Some("-Encoding"),
            None,
            ArgSpec::required(
                "encoding",
                "Text encoding",
                ValueSource::Enum(PS_ENCODING_ENUM),
            ),
            "Specify file character encoding",
        ),
    ])
    .with_args(&[PATHS_REQ]),
    CommandSpec::builtin(
        "Select-String",
        "Find text matches in strings and files",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["sls"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Pattern"),
            None,
            ArgSpec::required("pattern", "Regex or literal pattern", ValueSource::Freeform),
            "Pattern to search for",
        )
        .common(),
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "File path(s) to search").common(),
        FlagSpec::short_only("-CaseSensitive", "Match case strictly"),
        FlagSpec::short_only("-SimpleMatch", "Use plain substring match instead of regex"),
        FlagSpec::with_value(
            Some("-Context"),
            None,
            ArgSpec::required("lines", "Context lines before,after", ValueSource::Freeform),
            "Capture lines before and after matches",
        ),
        FlagSpec::short_only("-List", "Return only the first match per file"),
        FlagSpec::short_only("-NotMatch", "Return lines that do not match"),
        FlagSpec::short_only("-AllMatches", "Find all matches per line"),
        FlagSpec::short_only(
            "-Quiet",
            "Return boolean indicating whether a match was found",
        ),
    ])
    .with_args(&[
        ArgSpec::required("pattern", "Search regex pattern", ValueSource::Freeform),
        PATHS_OPT,
    ]),
    CommandSpec::builtin(
        "Get-Process",
        "Get processes running on the local computer",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["gps", "ps"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Name"),
            None,
            ArgSpec::required("name", "Process name pattern", ValueSource::Freeform),
            "Filter by process name",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Id"),
            None,
            ArgSpec::required("pid", "Process ID", ValueSource::Freeform),
            "Filter by process ID",
        ),
        FlagSpec::short_only(
            "-IncludeUserName",
            "Include owner username (requires elevation)",
        ),
        FlagSpec::short_only("-FileVersionInfo", "Get file version metadata"),
    ])
    .with_args(&[ArgSpec::variadic(
        "name",
        "Process name(s)",
        false,
        ValueSource::Freeform,
    )]),
    CommandSpec::builtin(
        "Stop-Process",
        "Stop one or more running processes",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["spps", "kill"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Name"),
            None,
            ArgSpec::required("name", "Process name", ValueSource::Freeform),
            "Stop processes by name",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Id"),
            None,
            ArgSpec::required("pid", "Process ID", ValueSource::Freeform),
            "Stop processes by PID",
        )
        .common(),
        FlagSpec::short_only("-Force", "Stop processes without confirmation").common(),
        FlagSpec::short_only("-Confirm", "Prompt before stopping each process"),
        FlagSpec::short_only("-WhatIf", "Show what would happen without stopping"),
        FlagSpec::short_only("-PassThru", "Return stopped process objects"),
    ]),
    CommandSpec::builtin(
        "Get-Service",
        "Get Windows services on the machine",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["gsv"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Name"),
            None,
            ArgSpec::required("name", "Service name pattern", ValueSource::Freeform),
            "Filter by service name",
        )
        .common(),
        FlagSpec::with_value(
            Some("-DisplayName"),
            None,
            ArgSpec::required(
                "display-name",
                "Display name pattern",
                ValueSource::Freeform,
            ),
            "Filter by service display name",
        ),
        FlagSpec::short_only(
            "-DependentServices",
            "Get services depending on this service",
        ),
        FlagSpec::short_only("-RequiredServices", "Get services required by this service"),
    ])
    .with_args(&[ArgSpec::variadic(
        "name",
        "Service name(s)",
        false,
        ValueSource::Freeform,
    )]),
    CommandSpec::builtin(
        "Get-Command",
        "Discover PowerShell cmdlets, functions, aliases, and apps",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["gcm"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Name"),
            None,
            SHELL_CMD_OPT,
            "Command name or wildcard",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Module"),
            None,
            ArgSpec::required("module", "PowerShell module name", ValueSource::Freeform),
            "Filter commands exported by module",
        ),
        FlagSpec::with_value(
            Some("-CommandType"),
            None,
            ArgSpec::required(
                "type",
                "Command category",
                ValueSource::Enum(PS_CMD_TYPE_ENUM),
            ),
            "Filter by command type",
        )
        .common(),
        FlagSpec::short_only("-Syntax", "Display parameter sets and syntax"),
        FlagSpec::short_only("-All", "Show all commands including shadowed ones"),
    ])
    .with_args(&[SHELL_CMD_OPT]),
    CommandSpec::builtin(
        "Get-Help",
        "Display help documentation for PowerShell commands",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["help"])
    .with_flags(&[
        FlagSpec::short_only("-Full", "Display complete help including parameter details").common(),
        FlagSpec::short_only("-Examples", "Display command usage examples").common(),
        FlagSpec::short_only("-Detailed", "Display detailed descriptions and examples"),
        FlagSpec::short_only("-Online", "Open online documentation in browser"),
        FlagSpec::with_value(
            Some("-Parameter"),
            None,
            ArgSpec::required("param", "Parameter name", ValueSource::Freeform),
            "Display help for a specific parameter",
        ),
    ])
    .with_args(&[SHELL_CMD_OPT]),
    CommandSpec::builtin(
        "Copy-Item",
        "Copy files or directories to a new location",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["cpi", "cp", "copy"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "Source path"),
        FlagSpec::with_value(Some("-Destination"), None, PATH_REQ, "Destination path").common(),
        FlagSpec::short_only("-Recurse", "Copy directories recursively").common(),
        FlagSpec::short_only("-Force", "Overwrite read-only or existing targets").common(),
        FlagSpec::with_value(
            Some("-Filter"),
            None,
            ArgSpec::required("glob", "Filter pattern", ValueSource::Freeform),
            "Filter items to copy",
        ),
        FlagSpec::short_only("-WhatIf", "Preview copy without writing"),
    ])
    .with_args(&[PATH_REQ, PATH_OPT]),
    CommandSpec::builtin(
        "Move-Item",
        "Move an item from one location to another",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["mi", "mv", "move"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "Source path"),
        FlagSpec::with_value(Some("-Destination"), None, PATH_REQ, "Destination path").common(),
        FlagSpec::short_only("-Force", "Overwrite existing destination").common(),
        FlagSpec::short_only("-PassThru", "Return moved item object"),
        FlagSpec::short_only("-WhatIf", "Preview move without executing"),
    ])
    .with_args(&[PATH_REQ, PATH_OPT]),
    CommandSpec::builtin(
        "Remove-Item",
        "Delete files, folders, or registry keys",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["ri", "rm", "del", "erase", "rd", "rmdir"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "Path to delete"),
        FlagSpec::short_only("-Recurse", "Delete child items recursively").common(),
        FlagSpec::short_only("-Force", "Force removal of hidden or read-only items").common(),
        FlagSpec::short_only("-Confirm", "Prompt before deleting each item"),
        FlagSpec::short_only("-WhatIf", "Preview deletions without removing"),
    ])
    .with_args(&[PATHS_REQ]),
    CommandSpec::builtin(
        "New-Item",
        "Create a new file, directory, or symbolic link",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["ni"])
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "Path of new item"),
        FlagSpec::with_value(
            Some("-ItemType"),
            None,
            ArgSpec::required("type", "Item type", ValueSource::Enum(PS_ITEM_TYPE_ENUM)),
            "Type of item to create (File, Directory, ...)",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Value"),
            None,
            ArgSpec::required(
                "value",
                "Initial content or symlink target",
                ValueSource::Freeform,
            ),
            "Initial value for the created item",
        ),
        FlagSpec::short_only("-Force", "Create parent directories or overwrite existing").common(),
    ])
    .with_args(&[PATH_REQ]),
    CommandSpec::builtin(
        "Test-Path",
        "Check whether all elements of a path exist",
        PlatformFilter::POWERSHELL,
    )
    .with_flags(&[
        FlagSpec::with_value(Some("-Path"), None, PATH_REQ, "Path to test"),
        FlagSpec::with_value(
            Some("-PathType"),
            None,
            ArgSpec::required(
                "type",
                "Expected path type",
                ValueSource::Enum(PS_PATH_TYPE_ENUM),
            ),
            "Verify path is a Container, Leaf, or Any",
        )
        .common(),
        FlagSpec::short_only("-IsValid", "Validate path syntax regardless of existence"),
    ])
    .with_args(&[PATH_REQ]),
    CommandSpec::builtin(
        "Invoke-WebRequest",
        "Send HTTP/HTTPS request and return full response",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["iwr"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Uri"),
            None,
            ArgSpec::required("uri", "Request URL", ValueSource::Freeform),
            "Target URI",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Method"),
            None,
            ArgSpec::required(
                "method",
                "HTTP method",
                ValueSource::Enum(PS_HTTP_METHOD_ENUM),
            ),
            "HTTP request method",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Headers"),
            None,
            ArgSpec::required("hashtable", "Headers hashtable", ValueSource::Freeform),
            "HTTP request headers",
        ),
        FlagSpec::with_value(
            Some("-Body"),
            None,
            ArgSpec::required("body", "Request payload", ValueSource::Freeform),
            "HTTP request body",
        ),
        FlagSpec::with_value(
            Some("-OutFile"),
            None,
            ArgSpec::required("file", "Output file path", ValueSource::PATH_ANY),
            "Write response body to file",
        )
        .common(),
        FlagSpec::with_value(
            Some("-ContentType"),
            None,
            ArgSpec::required("mime", "Content-Type header", ValueSource::Freeform),
            "Request Content-Type MIME string",
        ),
        FlagSpec::short_only(
            "-SkipCertificateCheck",
            "Ignore TLS certificate validation errors",
        ),
    ])
    .with_args(&[ArgSpec::required(
        "uri",
        "Request URL",
        ValueSource::Freeform,
    )]),
    CommandSpec::builtin(
        "Invoke-RestMethod",
        "Send REST API request and deserialize JSON/XML",
        PlatformFilter::POWERSHELL,
    )
    .with_aliases(&["irm"])
    .with_flags(&[
        FlagSpec::with_value(
            Some("-Uri"),
            None,
            ArgSpec::required("uri", "REST endpoint URL", ValueSource::Freeform),
            "Target REST endpoint URI",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Method"),
            None,
            ArgSpec::required(
                "method",
                "HTTP method",
                ValueSource::Enum(PS_HTTP_METHOD_ENUM),
            ),
            "HTTP request method",
        )
        .common(),
        FlagSpec::with_value(
            Some("-Headers"),
            None,
            ArgSpec::required("hashtable", "Headers hashtable", ValueSource::Freeform),
            "HTTP request headers",
        ),
        FlagSpec::with_value(
            Some("-Body"),
            None,
            ArgSpec::required("body", "JSON or form payload", ValueSource::Freeform),
            "HTTP request body",
        ),
        FlagSpec::with_value(
            Some("-ContentType"),
            None,
            ArgSpec::required("mime", "Content-Type header", ValueSource::Freeform),
            "Request Content-Type MIME string",
        ),
        FlagSpec::with_value(
            Some("-OutFile"),
            None,
            ArgSpec::required("file", "Output file path", ValueSource::PATH_ANY),
            "Save response body to file",
        ),
    ])
    .with_args(&[ArgSpec::required(
        "uri",
        "REST endpoint URL",
        ValueSource::Freeform,
    )]),
    // -----------------------------------------------------------------------
    // Windows CMD Builtins & Native Commands (`PlatformFilter::CMD`)
    // -----------------------------------------------------------------------
    CommandSpec::builtin(
        "dir",
        "List files and subdirectories in a directory",
        PlatformFilter::CMD,
    )
    .with_flags(&[
        FlagSpec::short_only("/B", "Use bare format (names only)").common(),
        FlagSpec::short_only("/S", "List files in specified directory and subdirectories").common(),
        FlagSpec::short_only(
            "/A",
            "Display files with specified attributes (including hidden)",
        )
        .common(),
        FlagSpec::short_only("/W", "Use wide list format"),
        FlagSpec::short_only("/O", "Sort output order"),
        FlagSpec::short_only("/P", "Pause after each screenful"),
    ])
    .with_args(&[PATHS_OPT]),
    CommandSpec::builtin(
        "cd",
        "Change active directory or drive",
        PlatformFilter::CMD,
    )
    .with_aliases(&["chdir"])
    .with_flags(&[
        FlagSpec::short_only("/D", "Change current drive in addition to directory").common(),
    ])
    .with_args(&[DIR_OPT]),
    CommandSpec::builtin(
        "cls",
        "Clear the Command Prompt screen",
        PlatformFilter::CMD,
    ),
    CommandSpec::builtin(
        "copy",
        "Copy one or more files to another location",
        PlatformFilter::CMD,
    )
    .with_flags(&[
        FlagSpec::short_only("/Y", "Suppress confirmation prompt on overwrite").common(),
        FlagSpec::short_only("/-Y", "Prompt before overwriting existing destination"),
        FlagSpec::short_only("/V", "Verify new files are written correctly"),
        FlagSpec::short_only("/B", "Indicate a binary file"),
    ])
    .with_args(&[PATH_REQ, PATH_OPT]),
    CommandSpec::builtin(
        "move",
        "Move or rename files and directories",
        PlatformFilter::CMD,
    )
    .with_flags(&[
        FlagSpec::short_only("/Y", "Suppress overwrite confirmation prompt").common(),
        FlagSpec::short_only("/-Y", "Prompt before overwriting existing file"),
    ])
    .with_args(&[PATH_REQ, PATH_OPT]),
    CommandSpec::builtin("del", "Delete one or more files", PlatformFilter::CMD)
        .with_aliases(&["erase"])
        .with_flags(&[
            FlagSpec::short_only("/F", "Force deleting read-only files").common(),
            FlagSpec::short_only("/Q", "Quiet mode; do not ask confirmation on wildcards").common(),
            FlagSpec::short_only("/S", "Delete specified files from all subdirectories"),
            FlagSpec::short_only("/P", "Prompt for confirmation before deleting each file"),
        ])
        .with_args(&[PATHS_REQ]),
    CommandSpec::builtin("rd", "Remove (delete) a directory", PlatformFilter::CMD)
        .with_aliases(&["rmdir"])
        .with_flags(&[
            FlagSpec::short_only("/S", "Remove directory tree recursively").common(),
            FlagSpec::short_only("/Q", "Quiet mode; do not prompt with /S").common(),
        ])
        .with_args(&[DIRS_REQ]),
    CommandSpec::builtin("md", "Create one or more directories", PlatformFilter::CMD)
        .with_aliases(&["mkdir"])
        .with_args(&[PATHS_REQ]),
    CommandSpec::builtin(
        "type",
        "Display the contents of text file(s)",
        PlatformFilter::CMD,
    )
    .with_args(&[PATHS_REQ]),
    CommandSpec::builtin(
        "where",
        "Locate files matching pattern in PATH or directory",
        PlatformFilter::CMD,
    )
    .with_flags(&[
        FlagSpec::with_value(
            Some("/R"),
            None,
            ArgSpec::required("dir", "Root directory to search", ValueSource::PATH_DIRS),
            "Recursively search starting at directory",
        )
        .common(),
        FlagSpec::short_only("/Q", "Return exit code without displaying files"),
        FlagSpec::short_only("/F", "Display matched filenames in double quotes"),
        FlagSpec::short_only("/T", "Display file size, last modified date, and time"),
    ])
    .with_args(&[SHELL_CMDS_REQ]),
    CommandSpec::builtin(
        "set",
        "Display, set, or remove CMD environment variables",
        PlatformFilter::CMD,
    )
    .with_flags(&[
        FlagSpec::short_only("/A", "Evaluate numeric expression on right-hand side"),
        FlagSpec::short_only("/P", "Prompt user for variable value"),
    ])
    .with_args(&[ENV_VAR_ARG]),
    CommandSpec::new(
        "setx",
        "Persistently set user or system environment variables",
    )
    .with_platform(PlatformFilter::CMD)
    .with_flags(&[FlagSpec::short_only("/M", "Set variable in system environment (HKLM)").common()])
    .with_args(&[
        ArgSpec::required(
            "variable",
            "Environment variable name",
            ValueSource::Dynamic(DynamicProviderKind::EnvVars),
        ),
        ArgSpec::required("value", "Value to persist", ValueSource::Freeform),
    ]),
];
