//! Developer tooling CLI specifications (`git`, `gh`, `cargo`, `rustup`, JS/TS runtimes,
//! Python/pip/uv/pytest, Go, Make/Just/CMake, tmux, editors, and database CLIs).
//!
//! Wires rich live [`DynamicProviderKind`] sources for Git refs/branches/remotes/stashes/modified
//! files, Cargo packages/bins/examples/features, npm scripts, Makefile targets, and Just recipes.

use crate::types::{
    ArgSpec, CommandSpec, DynamicProviderKind, EnumValue, FlagSpec, PlatformFilter, SubcommandSpec,
    ValueSource,
};

// ---------------------------------------------------------------------------
// Shared Dynamic Value Sources & Enumerations
// ---------------------------------------------------------------------------

const GIT_MODIFIED_OR_PATH: &[ValueSource] = &[
    ValueSource::Dynamic(DynamicProviderKind::GitModifiedFiles),
    ValueSource::PATH_ANY,
];

const GIT_DIFF_SOURCES: &[ValueSource] = &[
    ValueSource::Dynamic(DynamicProviderKind::GitRefs),
    ValueSource::Dynamic(DynamicProviderKind::GitModifiedFiles),
    ValueSource::PATH_ANY,
];

const BUN_RUN_SOURCES: &[ValueSource] = &[
    ValueSource::Dynamic(DynamicProviderKind::NpmScripts),
    ValueSource::PATH_ANY,
];

const GIT_REF_OPT: ArgSpec = ArgSpec::optional(
    "ref",
    "Branch, tag, or commit reference",
    ValueSource::Dynamic(DynamicProviderKind::GitRefs),
);
const GIT_BRANCH_OPT: ArgSpec = ArgSpec::optional(
    "branch",
    "Branch name",
    ValueSource::Dynamic(DynamicProviderKind::GitBranches),
);
const GIT_REMOTE_OPT: ArgSpec = ArgSpec::optional(
    "remote",
    "Git remote name",
    ValueSource::Dynamic(DynamicProviderKind::GitRemotes),
);
const GIT_REMOTE_REQ: ArgSpec = ArgSpec::required(
    "remote",
    "Git remote name",
    ValueSource::Dynamic(DynamicProviderKind::GitRemotes),
);
const GIT_STASH_OPT: ArgSpec = ArgSpec::optional(
    "stash",
    "Stash reference (e.g. stash@{0})",
    ValueSource::Dynamic(DynamicProviderKind::GitStashes),
);
const GIT_TAG_OPT: ArgSpec = ArgSpec::optional(
    "tag",
    "Git tag name",
    ValueSource::Dynamic(DynamicProviderKind::GitTags),
);

const PATH_REQ: ArgSpec =
    ArgSpec::required("path", "File or directory path", ValueSource::PATH_ANY);
const PATHS_OPT: ArgSpec = ArgSpec::variadic(
    "path",
    "File or directory path(s)",
    false,
    ValueSource::PATH_ANY,
);
const DIR_REQ: ArgSpec = ArgSpec::required("dir", "Directory path", ValueSource::PATH_DIRS);
const DIR_OPT: ArgSpec = ArgSpec::optional("dir", "Directory path", ValueSource::PATH_DIRS);

const COLOR_AUTO_ENUM: &[EnumValue] = &[
    EnumValue::new("auto", "Enable color on TTY"),
    EnumValue::new("always", "Always emit ANSI colors"),
    EnumValue::new("never", "Disable colors"),
];

const GIT_UNTRACKED_ENUM: &[EnumValue] = &[
    EnumValue::new("normal", "Show untracked files and directories"),
    EnumValue::new("all", "Also show individual files in untracked directories"),
    EnumValue::new("no", "Show no untracked files"),
];

const PIP_FORMAT_ENUM: &[EnumValue] = &[
    EnumValue::new("columns", "Tabular columns layout"),
    EnumValue::new("freeze", "requirements.txt freeze format"),
    EnumValue::new("json", "Machine-readable JSON array"),
];

const PYTEST_TB_ENUM: &[EnumValue] = &[
    EnumValue::new("auto", "Long for first/last failure, short for others"),
    EnumValue::new("short", "Shorter traceback format"),
    EnumValue::new("long", "Exhaustive informative traceback"),
    EnumValue::new("line", "One line per failure"),
    EnumValue::new("native", "Python standard library traceback"),
    EnumValue::new("no", "No traceback output"),
];

const CMAKE_GENERATOR_ENUM: &[EnumValue] = &[
    EnumValue::new("Ninja", "Fast Ninja build system"),
    EnumValue::new("Unix Makefiles", "Standard GNU/Unix Makefiles"),
    EnumValue::new("Visual Studio 17 2022", "Visual Studio 2022 MSBuild"),
    EnumValue::new("Xcode", "Apple Xcode project"),
];

const CMAKE_CONFIG_ENUM: &[EnumValue] = &[
    EnumValue::new("Debug", "Debug symbols, unoptimized"),
    EnumValue::new("Release", "Full optimization, no debug info"),
    EnumValue::new("RelWithDebInfo", "Optimized with debug symbols"),
    EnumValue::new("MinSizeRel", "Size-optimized release"),
];

// ---------------------------------------------------------------------------
// Git
// ---------------------------------------------------------------------------

const GIT_GLOBAL_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-C"),
        None,
        DIR_REQ,
        "Run as if git was started in directory",
    ),
    FlagSpec::with_value(
        Some("-c"),
        None,
        ArgSpec::required("key=val", "Config override", ValueSource::Freeform),
        "Pass a configuration parameter to the command",
    )
    .repeatable(),
    FlagSpec::with_value(
        None,
        Some("--git-dir"),
        DIR_REQ,
        "Set path to repository (.git directory)",
    ),
    FlagSpec::with_value(
        None,
        Some("--work-tree"),
        DIR_REQ,
        "Set path to working tree",
    ),
    FlagSpec::long_only("--no-pager", "Do not pipe Git output into a pager"),
];

const GIT_STASH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "push",
        "Save local modifications to a new stash entry",
        &[
            FlagSpec::with_value(
                Some("-m"),
                Some("--message"),
                ArgSpec::required("message", "Stash description", ValueSource::Freeform),
                "Set stash description",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-u"),
                Some("--include-untracked"),
                "Include untracked files",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--patch"),
                "Interactively select hunks to stash",
            ),
            FlagSpec::bool_flag(
                Some("-k"),
                Some("--keep-index"),
                "Keep staged changes intact",
            ),
            FlagSpec::bool_flag(
                Some("-S"),
                Some("--staged"),
                "Stash only currently staged changes",
            ),
        ],
        &[ArgSpec::variadic(
            "path",
            "Specific modified file(s) to stash",
            false,
            ValueSource::AnyOf(GIT_MODIFIED_OR_PATH),
        )],
    ),
    SubcommandSpec::with_args(
        "pop",
        "Apply a stash entry and remove it from the stash list",
        &[
            FlagSpec::long_only("--index", "Attempt to reinstate staged index changes too"),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Be quiet"),
        ],
        &[GIT_STASH_OPT],
    ),
    SubcommandSpec::with_args(
        "apply",
        "Apply a stash entry without dropping it",
        &[
            FlagSpec::long_only("--index", "Reinstate staged index changes too"),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Be quiet"),
        ],
        &[GIT_STASH_OPT],
    ),
    SubcommandSpec::simple(
        "list",
        "List all saved stash entries",
        &[
            FlagSpec::long_only("--stat", "Show diffstat summary"),
            FlagSpec::long_only("--oneline", "Show one line per stash"),
        ],
    ),
    SubcommandSpec::with_args(
        "drop",
        "Remove a single stash entry",
        &[FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Be quiet")],
        &[GIT_STASH_OPT],
    ),
    SubcommandSpec::with_args(
        "show",
        "Show changes recorded in a stash entry",
        &[
            FlagSpec::bool_flag(Some("-p"), Some("--patch"), "Show full diff patch").common(),
            FlagSpec::long_only("--stat", "Show diffstat summary"),
        ],
        &[GIT_STASH_OPT],
    ),
    SubcommandSpec::simple("clear", "Remove all stash entries", &[]),
];

const GIT_REMOTE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "add",
        "Add a new remote repository",
        &[FlagSpec::short_only("-f", "Fetch immediately after adding")],
        &[
            ArgSpec::required("name", "Remote name (e.g. upstream)", ValueSource::Freeform),
            ArgSpec::required("url", "Repository URL", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove a configured remote",
        &[],
        &[GIT_REMOTE_REQ],
    )
    .with_aliases(&["rm"]),
    SubcommandSpec::with_args(
        "rename",
        "Rename an existing remote",
        &[],
        &[
            GIT_REMOTE_REQ,
            ArgSpec::required("new-name", "New remote name", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "set-url",
        "Change the URL of a remote",
        &[FlagSpec::long_only(
            "--push",
            "Manipulate push URLs instead of fetch URLs",
        )],
        &[
            GIT_REMOTE_REQ,
            ArgSpec::required("new-url", "New repository URL", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "show",
        "Show detailed info about a remote",
        &[FlagSpec::short_only("-n", "Do not query remote heads")],
        &[GIT_REMOTE_OPT],
    ),
    SubcommandSpec::with_args(
        "prune",
        "Delete stale remote-tracking branches",
        &[FlagSpec::long_only(
            "--dry-run",
            "Report what would be pruned",
        )],
        &[GIT_REMOTE_REQ],
    ),
];

const GIT_WORKTREE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "add",
        "Create a linked working tree",
        &[
            FlagSpec::with_value(
                Some("-b"),
                None,
                ArgSpec::required("new-branch", "New branch name", ValueSource::Freeform),
                "Create a new branch",
            )
            .common()
            .conflicts_with(&["-B"]),
            FlagSpec::with_value(
                Some("-B"),
                None,
                ArgSpec::required(
                    "branch",
                    "Branch name to create or reset",
                    ValueSource::Freeform,
                ),
                "Create or reset a branch",
            )
            .conflicts_with(&["-b"]),
            FlagSpec::bool_flag(
                Some("-d"),
                Some("--detach"),
                "Detach HEAD in new working tree",
            ),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Checkout even if already checked out",
            ),
        ],
        &[
            ArgSpec::required(
                "path",
                "Target directory for linked worktree",
                ValueSource::PATH_DIRS,
            ),
            GIT_REF_OPT,
        ],
    ),
    SubcommandSpec::simple(
        "list",
        "List details of each working tree",
        &[FlagSpec::long_only(
            "--porcelain",
            "Machine-readable output",
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove a linked working tree",
        &[
            FlagSpec::bool_flag(Some("-f"), Some("--force"), "Force removal even if dirty")
                .common(),
        ],
        &[ArgSpec::required(
            "worktree",
            "Worktree directory path",
            ValueSource::PATH_DIRS,
        )],
    ),
    SubcommandSpec::simple(
        "prune",
        "Prune stale working tree administrative files",
        &[FlagSpec::bool_flag(
            Some("-n"),
            Some("--dry-run"),
            "Do not remove anything",
        )],
    ),
];

const GIT_BISECT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "start",
        "Start a binary search session",
        &[],
        &[GIT_REF_OPT, GIT_REF_OPT],
    ),
    SubcommandSpec::with_args("good", "Mark commit as known good", &[], &[GIT_REF_OPT]),
    SubcommandSpec::with_args("bad", "Mark commit as known bad", &[], &[GIT_REF_OPT]),
    SubcommandSpec::with_args("skip", "Skip current commit", &[], &[GIT_REF_OPT]),
    SubcommandSpec::simple("reset", "Finish bisect and return to original HEAD", &[]),
    SubcommandSpec::with_args(
        "run",
        "Automate bisect using a command",
        &[],
        &[ArgSpec::required(
            "cmd",
            "Test command",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("log", "Show bisect log so far", &[]),
];

const GIT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "status",
        "Show the working tree status",
        &[
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--short"),
                "Give output in compact short format",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-b"),
                Some("--branch"),
                "Show branch and tracking info",
            )
            .common(),
            FlagSpec::with_value(
                Some("-u"),
                Some("--untracked-files"),
                ArgSpec::required(
                    "mode",
                    "Untracked display mode",
                    ValueSource::Enum(GIT_UNTRACKED_ENUM),
                ),
                "Show untracked files",
            ),
            FlagSpec::long_only("--ignored", "Show ignored files as well"),
            FlagSpec::long_only("--porcelain", "Machine-readable output format"),
        ],
    ),
    SubcommandSpec::with_args(
        "add",
        "Add file contents to the staging index",
        &[
            FlagSpec::bool_flag(
                Some("-A"),
                Some("--all"),
                "Stage all modified, new, and deleted files",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--patch"),
                "Interactively choose hunks to stage",
            )
            .common(),
            FlagSpec::bool_flag(Some("-u"), Some("--update"), "Update tracked files only").common(),
            FlagSpec::bool_flag(Some("-n"), Some("--dry-run"), "Don't actually add files"),
            FlagSpec::bool_flag(Some("-f"), Some("--force"), "Allow adding ignored files"),
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--interactive"),
                "Interactive staging menu",
            ),
        ],
        &[ArgSpec::variadic(
            "path",
            "Modified files or paths to stage",
            true,
            ValueSource::AnyOf(GIT_MODIFIED_OR_PATH),
        )],
    ),
    SubcommandSpec::simple(
        "commit",
        "Record staged changes to the repository",
        &[
            FlagSpec::with_value(
                Some("-m"),
                Some("--message"),
                ArgSpec::required("message", "Commit message", ValueSource::Freeform),
                "Use the given string as the commit message",
            )
            .common(),
            FlagSpec::long_only("--amend", "Replace the tip of the current branch").common(),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Automatically stage modified and deleted tracked files",
            )
            .common(),
            FlagSpec::long_only(
                "--no-edit",
                "Use previous commit message without launching editor",
            ),
            FlagSpec::long_only("--no-verify", "Bypass pre-commit and commit-msg hooks"),
            FlagSpec::bool_flag(Some("-s"), Some("--signoff"), "Add Signed-off-by trailer"),
            FlagSpec::bool_flag(Some("-S"), Some("--gpg-sign"), "GPG-sign commit"),
            FlagSpec::with_value(
                None,
                Some("--fixup"),
                ArgSpec::required(
                    "commit",
                    "Target commit",
                    ValueSource::Dynamic(DynamicProviderKind::GitRefs),
                ),
                "Construct a fixup! commit for autosquash",
            ),
            FlagSpec::long_only("--allow-empty", "Allow creating a commit with no changes"),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Show unified diff in commit message editor",
            ),
        ],
    ),
    SubcommandSpec::with_args(
        "checkout",
        "Switch branches or restore working tree files",
        &[
            FlagSpec::with_value(
                Some("-b"),
                None,
                ArgSpec::required(
                    "new-branch",
                    "Name for the new branch",
                    ValueSource::Freeform,
                ),
                "Create and switch to a new branch",
            )
            .common()
            .conflicts_with(&["-B"]),
            FlagSpec::with_value(
                Some("-B"),
                None,
                ArgSpec::required(
                    "new-branch",
                    "Branch name to create or reset",
                    ValueSource::Freeform,
                ),
                "Create or reset branch and switch to it",
            )
            .conflicts_with(&["-b"]),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Proceed even if index/working tree differs",
            ),
            FlagSpec::bool_flag(
                Some("-t"),
                Some("--track"),
                "Set up upstream tracking configuration",
            ),
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--patch"),
                "Interactively select hunks to checkout",
            ),
        ],
        &[
            ArgSpec::optional(
                "branch",
                "Branch, tag, or commit to checkout",
                ValueSource::Dynamic(DynamicProviderKind::GitRefs),
            ),
            PATHS_OPT,
        ],
    ),
    SubcommandSpec::with_args(
        "switch",
        "Switch branches safely",
        &[
            FlagSpec::with_value(
                Some("-c"),
                Some("--create"),
                ArgSpec::required(
                    "new-branch",
                    "Name for the new branch",
                    ValueSource::Freeform,
                ),
                "Create and switch to a new branch",
            )
            .common()
            .conflicts_with(&["-C", "--force-create"]),
            FlagSpec::with_value(
                Some("-C"),
                Some("--force-create"),
                ArgSpec::required(
                    "new-branch",
                    "Branch name to create or reset",
                    ValueSource::Freeform,
                ),
                "Create or reset branch and switch to it",
            )
            .conflicts_with(&["-c", "--create"]),
            FlagSpec::bool_flag(
                Some("-d"),
                Some("--detach"),
                "Switch to a commit in detached HEAD state",
            ),
            FlagSpec::bool_flag(Some("-t"), Some("--track"), "Set up upstream configuration"),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Discard local changes when switching",
            ),
        ],
        &[GIT_BRANCH_OPT],
    ),
    SubcommandSpec::with_args(
        "restore",
        "Restore working tree or staged index files",
        &[
            FlagSpec::bool_flag(
                Some("-S"),
                Some("--staged"),
                "Restore the staging index (unstage)",
            )
            .common(),
            FlagSpec::bool_flag(Some("-W"), Some("--worktree"), "Restore working tree files"),
            FlagSpec::with_value(
                Some("-s"),
                Some("--source"),
                ArgSpec::required(
                    "tree",
                    "Source ref or commit",
                    ValueSource::Dynamic(DynamicProviderKind::GitRefs),
                ),
                "Restore files from specified commit/tree",
            ),
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--patch"),
                "Interactively select hunks to restore",
            ),
        ],
        &[ArgSpec::variadic(
            "path",
            "Modified file(s) to restore",
            true,
            ValueSource::AnyOf(GIT_MODIFIED_OR_PATH),
        )],
    ),
    SubcommandSpec::with_args(
        "branch",
        "List, create, rename, or delete branches",
        &[
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "List both local and remote-tracking branches",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--remotes"),
                "List remote-tracking branches",
            )
            .common(),
            FlagSpec::bool_flag(Some("-d"), Some("--delete"), "Delete a merged branch")
                .common()
                .conflicts_with(&["-D"]),
            FlagSpec::short_only("-D", "Force-delete a branch regardless of merge status")
                .common()
                .conflicts_with(&["-d", "--delete"]),
            FlagSpec::bool_flag(Some("-m"), Some("--move"), "Move/rename a branch"),
            FlagSpec::short_only("-M", "Force move/rename a branch"),
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--verbose"),
                "Show commit hash and subject for each branch",
            ),
            FlagSpec::long_only("--show-current", "Print the name of the current branch"),
            FlagSpec::with_value(
                None,
                Some("--set-upstream-to"),
                ArgSpec::required(
                    "upstream",
                    "Upstream branch",
                    ValueSource::Dynamic(DynamicProviderKind::GitRefs),
                ),
                "Set branch tracking information",
            ),
        ],
        &[ArgSpec::variadic(
            "branch",
            "Branch name(s)",
            false,
            ValueSource::Dynamic(DynamicProviderKind::GitBranches),
        )],
    ),
    SubcommandSpec::with_args(
        "merge",
        "Join two or more development histories together",
        &[
            FlagSpec::long_only("--no-ff", "Always create a merge commit")
                .common()
                .conflicts_with(&["--ff-only", "--squash"]),
            FlagSpec::long_only(
                "--ff-only",
                "Refuse to merge unless fast-forward is possible",
            )
            .common()
            .conflicts_with(&["--no-ff", "--squash"]),
            FlagSpec::long_only("--squash", "Squash all changes into a single staged set")
                .conflicts_with(&["--no-ff", "--ff-only"]),
            FlagSpec::long_only("--abort", "Abort current conflict resolution")
                .conflicts_with(&["--continue"]),
            FlagSpec::long_only("--continue", "Conclude merge after resolving conflicts")
                .conflicts_with(&["--abort"]),
            FlagSpec::long_only("--no-commit", "Perform merge without auto-committing"),
        ],
        &[ArgSpec::variadic(
            "branch",
            "Branch or commit to merge",
            false,
            ValueSource::Dynamic(DynamicProviderKind::GitRefs),
        )],
    ),
    SubcommandSpec::with_args(
        "rebase",
        "Reapply commits on top of another base tip",
        &[
            FlagSpec::bool_flag(
                Some("-i"),
                Some("--interactive"),
                "Interactively reorder/edit commits",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--onto"),
                ArgSpec::required(
                    "newbase",
                    "New base commit/branch",
                    ValueSource::Dynamic(DynamicProviderKind::GitRefs),
                ),
                "Replay commits onto a specific target",
            ),
            FlagSpec::long_only("--continue", "Continue rebase after resolving conflicts")
                .conflicts_with(&["--abort", "--skip"]),
            FlagSpec::long_only("--abort", "Abort rebase and restore original branch")
                .conflicts_with(&["--continue", "--skip"]),
            FlagSpec::long_only("--skip", "Skip current conflicting patch")
                .conflicts_with(&["--continue", "--abort"]),
            FlagSpec::long_only(
                "--autosquash",
                "Automatically arrange fixup!/squash! commits",
            ),
            FlagSpec::long_only("--autostash", "Automatically stash/pop dirty working tree"),
        ],
        &[ArgSpec::optional(
            "upstream",
            "Upstream branch or commit",
            ValueSource::Dynamic(DynamicProviderKind::GitRefs),
        )],
    ),
    SubcommandSpec::with_args(
        "push",
        "Update remote refs along with associated objects",
        &[
            FlagSpec::bool_flag(
                Some("-u"),
                Some("--set-upstream"),
                "Set upstream tracking reference",
            )
            .common(),
            FlagSpec::long_only(
                "--force-with-lease",
                "Safely force push only if remote matches expected ref",
            )
            .common()
            .conflicts_with(&["-f", "--force"]),
            FlagSpec::bool_flag(Some("-f"), Some("--force"), "Force overwrite remote refs")
                .conflicts_with(&["--force-with-lease"]),
            FlagSpec::long_only("--tags", "Push all tags under refs/tags").common(),
            FlagSpec::long_only("--delete", "Delete matching remote branches"),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--dry-run"),
                "Simulate push without sending",
            ),
            FlagSpec::long_only("--no-verify", "Bypass pre-push hook"),
        ],
        &[
            GIT_REMOTE_OPT,
            ArgSpec::variadic(
                "branch",
                "Branch or refspec to push",
                false,
                ValueSource::Dynamic(DynamicProviderKind::GitBranches),
            ),
        ],
    ),
    SubcommandSpec::with_args(
        "pull",
        "Fetch from and integrate with another repository or local branch",
        &[
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--rebase"),
                "Rebase current branch on top of upstream",
            )
            .common()
            .conflicts_with(&["--no-rebase", "--ff-only"]),
            FlagSpec::long_only("--no-rebase", "Merge instead of rebasing")
                .conflicts_with(&["-r", "--rebase"]),
            FlagSpec::long_only("--ff-only", "Only allow fast-forward updates")
                .common()
                .conflicts_with(&["-r", "--rebase"]),
            FlagSpec::long_only("--autostash", "Stash local changes before pull and reapply"),
            FlagSpec::long_only("--prune", "Remove deleted remote-tracking branches"),
            FlagSpec::long_only("--tags", "Fetch all tags from remote"),
        ],
        &[GIT_REMOTE_OPT, GIT_BRANCH_OPT],
    ),
    SubcommandSpec::with_args(
        "fetch",
        "Download objects and refs from another repository",
        &[
            FlagSpec::long_only("--all", "Fetch all remotes").common(),
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--prune"),
                "Remove deleted remote-tracking refs",
            )
            .common(),
            FlagSpec::bool_flag(Some("-t"), Some("--tags"), "Fetch all tags from remote"),
            FlagSpec::with_value(
                None,
                Some("--depth"),
                ArgSpec::required("n", "Commit depth", ValueSource::Freeform),
                "Limit fetching to specified number of commits",
            ),
            FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Verbose fetch output"),
        ],
        &[GIT_REMOTE_OPT],
    ),
    SubcommandSpec::with_args(
        "diff",
        "Show changes between commits, commit and working tree, etc.",
        &[
            FlagSpec::long_only("--staged", "Show staged changes against HEAD").common(),
            FlagSpec::long_only("--cached", "Synonym for --staged"),
            FlagSpec::long_only("--stat", "Show diffstat summary").common(),
            FlagSpec::long_only("--name-only", "Show only names of changed files"),
            FlagSpec::long_only("--name-status", "Show names and status of changed files"),
            FlagSpec::long_only("--word-diff", "Show inline word-level diff"),
        ],
        &[ArgSpec::variadic(
            "target",
            "Ref(s) or modified file path(s)",
            false,
            ValueSource::AnyOf(GIT_DIFF_SOURCES),
        )],
    ),
    SubcommandSpec::with_args(
        "log",
        "Show commit logs",
        &[
            FlagSpec::long_only("--oneline", "Compact one line per commit").common(),
            FlagSpec::long_only("--graph", "Draw ASCII commit graph").common(),
            FlagSpec::long_only("--all", "Show commits from all refs").common(),
            FlagSpec::long_only("--decorate", "Print ref names next to commits"),
            FlagSpec::long_only("--stat", "Show diffstat for each commit"),
            FlagSpec::bool_flag(Some("-p"), Some("--patch"), "Show full patch per commit"),
            FlagSpec::with_value(
                Some("-n"),
                Some("--max-count"),
                ArgSpec::required("n", "Max commits", ValueSource::Freeform),
                "Limit number of commits to output",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--grep"),
                ArgSpec::required("pattern", "Commit message regex", ValueSource::Freeform),
                "Filter commits by message",
            ),
            FlagSpec::with_value(
                None,
                Some("--author"),
                ArgSpec::required("author", "Author pattern", ValueSource::Freeform),
                "Filter commits by author",
            ),
            FlagSpec::with_value(
                None,
                Some("--since"),
                ArgSpec::required("date", "Date/time expression", ValueSource::Freeform),
                "Show commits more recent than date",
            ),
        ],
        &[GIT_REF_OPT],
    ),
    SubcommandSpec::with_args(
        "show",
        "Show commits, tags, trees, or blobs",
        &[
            FlagSpec::long_only("--stat", "Show diffstat summary").common(),
            FlagSpec::long_only("--name-only", "Show only modified file names"),
            FlagSpec::long_only("--name-status", "Show file names and change status"),
        ],
        &[GIT_REF_OPT],
    ),
    SubcommandSpec::with_nested(
        "stash",
        "Stash changes in a dirty working directory",
        &[FlagSpec::bool_flag(
            Some("-u"),
            Some("--include-untracked"),
            "Include untracked files",
        )],
        GIT_STASH_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "remote",
        "Manage tracked remote repositories",
        &[FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Show remote URLs").common()],
        GIT_REMOTE_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "tag",
        "Create, list, delete, or verify tags",
        &[
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--annotate"),
                "Create an annotated tag object",
            )
            .common(),
            FlagSpec::with_value(
                Some("-m"),
                Some("--message"),
                ArgSpec::required("message", "Tag message", ValueSource::Freeform),
                "Annotation message for tag",
            )
            .common(),
            FlagSpec::bool_flag(Some("-d"), Some("--delete"), "Delete existing tags").common(),
            FlagSpec::bool_flag(Some("-l"), Some("--list"), "List tags matching pattern"),
            FlagSpec::bool_flag(Some("-s"), Some("--sign"), "Make a GPG-signed tag"),
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Replace existing tag with same name",
            ),
        ],
        &[GIT_TAG_OPT],
    ),
    SubcommandSpec::with_args(
        "cherry-pick",
        "Apply changes introduced by existing commits",
        &[
            FlagSpec::long_only(
                "--continue",
                "Continue cherry-pick after resolving conflicts",
            )
            .conflicts_with(&["--abort", "--skip"]),
            FlagSpec::long_only("--abort", "Cancel cherry-pick and restore state")
                .conflicts_with(&["--continue", "--skip"]),
            FlagSpec::long_only("--skip", "Skip current commit")
                .conflicts_with(&["--continue", "--abort"]),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--no-commit"),
                "Apply changes without committing",
            ),
            FlagSpec::short_only("-x", "Append '(cherry picked from commit ...)' trailer"),
        ],
        &[ArgSpec::variadic(
            "commit",
            "Commit(s) to cherry-pick",
            false,
            ValueSource::Dynamic(DynamicProviderKind::GitRefs),
        )],
    ),
    SubcommandSpec::with_args(
        "reset",
        "Reset current HEAD to the specified state",
        &[
            FlagSpec::long_only("--soft", "Move HEAD only; keep index and working tree")
                .common()
                .conflicts_with(&["--mixed", "--hard"]),
            FlagSpec::long_only("--mixed", "Reset index; preserve working tree (default)")
                .common()
                .conflicts_with(&["--soft", "--hard"]),
            FlagSpec::long_only("--hard", "Reset index and discard all working tree changes")
                .common()
                .conflicts_with(&["--soft", "--mixed"]),
            FlagSpec::bool_flag(Some("-p"), Some("--patch"), "Interactively reset hunks"),
        ],
        &[GIT_REF_OPT, PATHS_OPT],
    ),
    SubcommandSpec::with_nested(
        "worktree",
        "Manage multiple linked working trees",
        &[],
        GIT_WORKTREE_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "bisect",
        "Use binary search to find the commit introducing a bug",
        &[],
        GIT_BISECT_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "clone",
        "Clone a repository into a new directory",
        &[
            FlagSpec::with_value(
                None,
                Some("--depth"),
                ArgSpec::required("n", "Shallow history depth", ValueSource::Freeform),
                "Create a shallow clone",
            )
            .common(),
            FlagSpec::with_value(
                Some("-b"),
                Some("--branch"),
                ArgSpec::required("branch", "Branch or tag", ValueSource::Freeform),
                "Checkout specified branch",
            )
            .common(),
            FlagSpec::long_only("--recurse-submodules", "Initialize and clone submodules"),
            FlagSpec::long_only(
                "--single-branch",
                "Clone only the history leading to one branch",
            ),
        ],
        &[
            ArgSpec::required(
                "repository",
                "Repository URL or path",
                ValueSource::Freeform,
            ),
            DIR_OPT,
        ],
    ),
    SubcommandSpec::with_args(
        "init",
        "Create an empty Git repository",
        &[
            FlagSpec::with_value(
                Some("-b"),
                Some("--initial-branch"),
                ArgSpec::required("name", "Initial branch name", ValueSource::Freeform),
                "Use specified name for initial branch",
            )
            .common(),
            FlagSpec::long_only("--bare", "Create a bare repository"),
        ],
        &[DIR_OPT],
    ),
    SubcommandSpec::simple(
        "clean",
        "Remove untracked files from the working tree",
        &[
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Force deletion of untracked files",
            )
            .common(),
            FlagSpec::short_only("-d", "Remove untracked directories too").common(),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--dry-run"),
                "Show what would be removed without deleting",
            )
            .common(),
            FlagSpec::short_only("-x", "Also remove ignored files"),
        ],
    ),
];

// ---------------------------------------------------------------------------
// GitHub CLI (`gh`)
// ---------------------------------------------------------------------------

const GH_PR_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "list",
        "List pull requests in this repository",
        &[FlagSpec::with_value(
            Some("-s"),
            Some("--state"),
            ArgSpec::required(
                "state",
                "PR state",
                ValueSource::Enum(&[
                    EnumValue::new("open", "Open PRs"),
                    EnumValue::new("closed", "Closed PRs"),
                    EnumValue::new("merged", "Merged PRs"),
                    EnumValue::new("all", "All PRs"),
                ]),
            ),
            "Filter by state",
        )
        .common()],
    ),
    SubcommandSpec::with_args(
        "view",
        "View a pull request",
        &[FlagSpec::bool_flag(Some("-w"), Some("--web"), "Open PR in browser").common()],
        &[ArgSpec::optional(
            "number",
            "PR number, URL, or branch",
            ValueSource::Dynamic(DynamicProviderKind::GitBranches),
        )],
    ),
    SubcommandSpec::simple(
        "create",
        "Create a pull request",
        &[
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--fill"),
                "Auto-fill title and body from commits",
            )
            .common(),
            FlagSpec::bool_flag(Some("-d"), Some("--draft"), "Mark PR as draft").common(),
            FlagSpec::bool_flag(Some("-w"), Some("--web"), "Open browser to create PR"),
            FlagSpec::with_value(
                Some("-B"),
                Some("--base"),
                ArgSpec::required(
                    "branch",
                    "Target base branch",
                    ValueSource::Dynamic(DynamicProviderKind::GitBranches),
                ),
                "Base branch for PR",
            ),
        ],
    ),
    SubcommandSpec::with_args(
        "checkout",
        "Check out a pull request in Git",
        &[],
        &[ArgSpec::required(
            "number",
            "PR number or URL",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "merge",
        "Merge a pull request",
        &[
            FlagSpec::bool_flag(Some("-s"), Some("--squash"), "Squash and merge").common(),
            FlagSpec::bool_flag(Some("-r"), Some("--rebase"), "Rebase and merge"),
            FlagSpec::bool_flag(Some("-m"), Some("--merge"), "Create merge commit"),
            FlagSpec::bool_flag(
                Some("-d"),
                Some("--delete-branch"),
                "Delete branch after merge",
            )
            .common(),
            FlagSpec::long_only("--auto", "Enable auto-merge"),
        ],
        &[ArgSpec::optional(
            "number",
            "PR number",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "diff",
        "View changes in a pull request",
        &[],
        &[ArgSpec::optional(
            "number",
            "PR number",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "checks",
        "View CI status checks for a pull request",
        &[FlagSpec::long_only("--watch", "Watch checks until completion").common()],
        &[ArgSpec::optional(
            "number",
            "PR number",
            ValueSource::Freeform,
        )],
    ),
];

const GH_ISSUE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List issues in this repository", &[]),
    SubcommandSpec::with_args(
        "view",
        "View an issue",
        &[FlagSpec::bool_flag(
            Some("-w"),
            Some("--web"),
            "Open in browser",
        )],
        &[ArgSpec::required(
            "number",
            "Issue number",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "create",
        "Create a new issue",
        &[FlagSpec::bool_flag(
            Some("-w"),
            Some("--web"),
            "Open browser to create issue",
        )],
    ),
    SubcommandSpec::with_args(
        "close",
        "Close an issue",
        &[],
        &[ArgSpec::required(
            "number",
            "Issue number",
            ValueSource::Freeform,
        )],
    ),
];

const GH_REPO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "clone",
        "Clone a GitHub repository locally",
        &[],
        &[
            ArgSpec::required(
                "owner/repo",
                "Repository slug or URL",
                ValueSource::Freeform,
            ),
            DIR_OPT,
        ],
    ),
    SubcommandSpec::with_args(
        "view",
        "View repository description and README",
        &[FlagSpec::bool_flag(
            Some("-w"),
            Some("--web"),
            "Open in browser",
        )],
        &[ArgSpec::optional(
            "owner/repo",
            "Repository slug",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "create",
        "Create a new GitHub repository",
        &[
            FlagSpec::long_only("--public", "Make repository public"),
            FlagSpec::long_only("--private", "Make repository private"),
        ],
    ),
];

const GH_RUN_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List recent workflow runs", &[]),
    SubcommandSpec::with_args(
        "view",
        "View a summary of a workflow run",
        &[FlagSpec::long_only("--log-failed", "View logs for failed steps").common()],
        &[ArgSpec::optional(
            "run-id",
            "Workflow run ID",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "watch",
        "Watch a workflow run until it completes",
        &[],
        &[ArgSpec::optional(
            "run-id",
            "Workflow run ID",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "rerun",
        "Rerun a workflow run",
        &[FlagSpec::long_only("--failed", "Rerun only failed jobs").common()],
        &[ArgSpec::optional(
            "run-id",
            "Workflow run ID",
            ValueSource::Freeform,
        )],
    ),
];

const GH_AUTH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("status", "View authentication status", &[]),
    SubcommandSpec::simple("login", "Authenticate with a GitHub host", &[]),
    SubcommandSpec::simple("logout", "Log out of a GitHub host", &[]),
    SubcommandSpec::simple("token", "Print active authentication token", &[]),
];

const GH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_nested("pr", "Manage pull requests", &[], GH_PR_SUBCOMMANDS),
    SubcommandSpec::with_nested("issue", "Manage issues", &[], GH_ISSUE_SUBCOMMANDS),
    SubcommandSpec::with_nested("repo", "Manage repositories", &[], GH_REPO_SUBCOMMANDS),
    SubcommandSpec::with_nested(
        "run",
        "View details about GitHub Actions workflow runs",
        &[],
        GH_RUN_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "auth",
        "Authenticate gh and git with GitHub",
        &[],
        GH_AUTH_SUBCOMMANDS,
    ),
];

// ---------------------------------------------------------------------------
// Cargo & Rustup
// ---------------------------------------------------------------------------

const CARGO_BUILD_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-p"),
        Some("--package"),
        ArgSpec::required(
            "pkg",
            "Workspace package name",
            ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
        ),
        "Package to build/check/test",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        None,
        Some("--bin"),
        ArgSpec::required(
            "name",
            "Binary target name",
            ValueSource::Dynamic(DynamicProviderKind::CargoBins),
        ),
        "Build or run only the specified binary",
    )
    .common(),
    FlagSpec::with_value(
        None,
        Some("--example"),
        ArgSpec::required(
            "name",
            "Example target name",
            ValueSource::Dynamic(DynamicProviderKind::CargoExamples),
        ),
        "Build or run only the specified example",
    ),
    FlagSpec::with_value(
        Some("-F"),
        Some("--features"),
        ArgSpec::required(
            "feature",
            "Cargo feature flag(s)",
            ValueSource::Dynamic(DynamicProviderKind::CargoFeatures),
        ),
        "Space or comma separated list of features to activate",
    )
    .common()
    .repeatable(),
    FlagSpec::bool_flag(
        Some("-r"),
        Some("--release"),
        "Build artifacts in release mode with optimizations",
    )
    .common(),
    FlagSpec::long_only(
        "--all-targets",
        "Check/build all targets (lib, bins, tests, benches, examples)",
    )
    .common(),
    FlagSpec::long_only("--workspace", "Operate on all packages in the workspace").common(),
    FlagSpec::long_only(
        "--no-default-features",
        "Do not activate the 'default' feature",
    ),
    FlagSpec::long_only("--all-features", "Activate all available features"),
    FlagSpec::long_only("--lib", "Operate on only this package's library"),
    FlagSpec::long_only("--bins", "Operate on all binaries"),
    FlagSpec::long_only("--tests", "Operate on all integration/unit test targets"),
    FlagSpec::with_value(
        None,
        Some("--target"),
        ArgSpec::required("triple", "Target triple", ValueSource::Freeform),
        "Build for target triple",
    ),
    FlagSpec::with_value(
        Some("-j"),
        Some("--jobs"),
        ArgSpec::required("n", "Parallel jobs", ValueSource::Freeform),
        "Number of parallel jobs",
    ),
    FlagSpec::with_value(
        None,
        Some("--manifest-path"),
        ArgSpec::required(
            "path",
            "Path to Cargo.toml",
            ValueSource::path_with_extensions(&["toml"]),
        ),
        "Path to Cargo.toml",
    ),
];

const CARGO_NEXTEST_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Build and run tests with cargo-nextest",
        CARGO_BUILD_FLAGS,
        &[ArgSpec::optional(
            "filter",
            "Test filter expression",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("list", "List tests that would be run", CARGO_BUILD_FLAGS),
];

const CARGO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("build", "Compile the current package", CARGO_BUILD_FLAGS)
        .with_aliases(&["b"]),
    SubcommandSpec::simple(
        "run",
        "Run a binary or example of the local package",
        CARGO_BUILD_FLAGS,
    )
    .with_aliases(&["r"]),
    SubcommandSpec::with_args(
        "test",
        "Execute unit and integration tests",
        CARGO_BUILD_FLAGS,
        &[ArgSpec::optional(
            "testname",
            "Test name filter",
            ValueSource::Freeform,
        )],
    )
    .with_aliases(&["t"]),
    SubcommandSpec::simple(
        "check",
        "Analyze the current package without codegen",
        CARGO_BUILD_FLAGS,
    )
    .with_aliases(&["c"]),
    SubcommandSpec::simple(
        "clippy",
        "Catch common mistakes and improve Rust code",
        CARGO_BUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "fmt",
        "Format Rust source files with rustfmt",
        &[
            FlagSpec::long_only("--check", "Run in check mode without modifying files").common(),
            FlagSpec::long_only("--all", "Format all workspace packages"),
        ],
    ),
    SubcommandSpec::with_args(
        "add",
        "Add dependencies to a Cargo.toml manifest",
        &[
            FlagSpec::long_only("--dev", "Add as development dependency").common(),
            FlagSpec::long_only("--build", "Add as build dependency"),
            FlagSpec::with_value(
                Some("-F"),
                Some("--features"),
                ArgSpec::required("features", "Crate features", ValueSource::Freeform),
                "Activate crate features",
            )
            .common(),
            FlagSpec::long_only("--no-default-features", "Disable default crate features"),
            FlagSpec::with_value(
                Some("-p"),
                Some("--package"),
                ArgSpec::required(
                    "pkg",
                    "Target workspace package",
                    ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
                ),
                "Package to modify",
            ),
        ],
        &[ArgSpec::variadic(
            "crate",
            "Crate name(s) to add",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove dependencies from Cargo.toml",
        &[FlagSpec::with_value(
            Some("-p"),
            Some("--package"),
            ArgSpec::required(
                "pkg",
                "Target package",
                ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
            ),
            "Package to modify",
        )],
        &[ArgSpec::variadic(
            "crate",
            "Dependency name(s)",
            true,
            ValueSource::Freeform,
        )],
    )
    .with_aliases(&["rm"]),
    SubcommandSpec::simple(
        "update",
        "Update dependencies as recorded in Cargo.lock",
        &[
            FlagSpec::with_value(
                Some("-p"),
                Some("--package"),
                ArgSpec::required(
                    "pkg",
                    "Package to update",
                    ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
                ),
                "Update only specified package",
            )
            .common(),
            FlagSpec::long_only("--dry-run", "Show updates without modifying Cargo.lock"),
        ],
    ),
    SubcommandSpec::simple(
        "doc",
        "Build package and dependency documentation",
        &[
            FlagSpec::long_only("--open", "Open docs in browser after building").common(),
            FlagSpec::long_only("--no-deps", "Do not build documentation for dependencies")
                .common(),
            FlagSpec::with_value(
                Some("-p"),
                Some("--package"),
                ArgSpec::required(
                    "pkg",
                    "Package",
                    ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
                ),
                "Package to document",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "bench",
        "Execute all benchmarks of a local package",
        CARGO_BUILD_FLAGS,
    ),
    SubcommandSpec::simple(
        "clean",
        "Remove target build artifacts",
        &[
            FlagSpec::with_value(
                Some("-p"),
                Some("--package"),
                ArgSpec::required(
                    "pkg",
                    "Package",
                    ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
                ),
                "Clean artifacts only for specified package",
            ),
            FlagSpec::long_only("--release", "Clean release artifacts only"),
        ],
    ),
    SubcommandSpec::simple(
        "publish",
        "Package and upload this crate to crates.io",
        &[
            FlagSpec::long_only("--dry-run", "Perform all checks without uploading").common(),
            FlagSpec::long_only(
                "--allow-dirty",
                "Allow publishing with dirty working directory",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "tree",
        "Display a tree visualization of dependency graph",
        &[
            FlagSpec::with_value(
                Some("-p"),
                Some("--package"),
                ArgSpec::required(
                    "pkg",
                    "Package",
                    ValueSource::Dynamic(DynamicProviderKind::CargoPackages),
                ),
                "Root package",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-d"),
                Some("--duplicates"),
                "Show only dependencies with multiple versions",
            )
            .common(),
            FlagSpec::with_value(
                Some("-i"),
                Some("--invert"),
                ArgSpec::required("spec", "Crate to invert", ValueSource::Freeform),
                "Show what depends on crate",
            ),
        ],
    ),
    SubcommandSpec::with_nested(
        "nextest",
        "Next-generation test runner for Rust",
        &[],
        CARGO_NEXTEST_SUBCOMMANDS,
    ),
];

const RUSTUP_TOOLCHAIN_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List installed toolchains", &[]),
    SubcommandSpec::with_args(
        "install",
        "Install or update a toolchain",
        &[],
        &[ArgSpec::required(
            "toolchain",
            "Toolchain (stable, nightly, 1.85)",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall a toolchain",
        &[],
        &[ArgSpec::required(
            "toolchain",
            "Toolchain name",
            ValueSource::Freeform,
        )],
    ),
];

const RUSTUP_TARGET_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "list",
        "List installed and available targets",
        &[FlagSpec::long_only("--installed", "Show only installed targets").common()],
    ),
    SubcommandSpec::with_args(
        "add",
        "Add a cross-compilation target",
        &[],
        &[ArgSpec::required(
            "target",
            "Target triple",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove a target",
        &[],
        &[ArgSpec::required(
            "target",
            "Target triple",
            ValueSource::Freeform,
        )],
    ),
];

const RUSTUP_COMPONENT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "list",
        "List installed and available components",
        &[FlagSpec::long_only("--installed", "Show only installed components").common()],
    ),
    SubcommandSpec::with_args(
        "add",
        "Add a component (clippy, rustfmt, rust-src)",
        &[],
        &[ArgSpec::required(
            "component",
            "Component name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove a component",
        &[],
        &[ArgSpec::required(
            "component",
            "Component name",
            ValueSource::Freeform,
        )],
    ),
];

const RUSTUP_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("update", "Update Rust toolchains and rustup", &[]),
    SubcommandSpec::simple("show", "Show active and installed toolchains", &[]),
    SubcommandSpec::with_args(
        "default",
        "Set default toolchain",
        &[],
        &[ArgSpec::required(
            "toolchain",
            "Toolchain name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_nested(
        "toolchain",
        "Modify or query installed toolchains",
        &[],
        RUSTUP_TOOLCHAIN_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "target",
        "Modify a toolchain's supported targets",
        &[],
        RUSTUP_TARGET_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "component",
        "Modify a toolchain's installed components",
        &[],
        RUSTUP_COMPONENT_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "override",
        "Modify directory toolchain overrides",
        &[],
        &[ArgSpec::optional(
            "subcommand",
            "set/unset/list",
            ValueSource::Freeform,
        )],
    ),
];

// ---------------------------------------------------------------------------
// Node / JS / TS Ecosystem (`npm`, `pnpm`, `yarn`, `bun`, `npx`, `node`, `deno`)
// ---------------------------------------------------------------------------

const NPM_SCRIPT_REQ: ArgSpec = ArgSpec::required(
    "script",
    "package.json script name",
    ValueSource::Dynamic(DynamicProviderKind::NpmScripts),
);

const NPM_INSTALL_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-D"),
        Some("--save-dev"),
        "Save package to devDependencies",
    )
    .common(),
    FlagSpec::bool_flag(Some("-g"), Some("--global"), "Install package globally").common(),
    FlagSpec::bool_flag(
        Some("-E"),
        Some("--save-exact"),
        "Pin exact version instead of semver range",
    ),
    FlagSpec::long_only("--legacy-peer-deps", "Ignore peerDependency conflicts"),
];

const NPM_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Run a script defined in package.json",
        &[],
        &[NPM_SCRIPT_REQ],
    ),
    SubcommandSpec::with_args(
        "install",
        "Install dependencies",
        NPM_INSTALL_FLAGS,
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            false,
            ValueSource::Freeform,
        )],
    )
    .with_aliases(&["i"]),
    SubcommandSpec::with_args(
        "uninstall",
        "Remove packages from dependencies",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    )
    .with_aliases(&["rm", "un"]),
    SubcommandSpec::simple("ci", "Clean install directly from package-lock.json", &[]),
    SubcommandSpec::simple("test", "Run package test script", &[]).with_aliases(&["t"]),
    SubcommandSpec::with_args(
        "exec",
        "Run a command from a local or remote npm package",
        &[],
        &[ArgSpec::required(
            "command",
            "Package binary",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("update", "Update packages to latest allowed versions", &[]),
    SubcommandSpec::simple(
        "audit",
        "Run a security vulnerability audit",
        &[FlagSpec::long_only("--fix", "Automatically install compatible fixes").common()],
    ),
    SubcommandSpec::simple(
        "publish",
        "Publish package to npm registry",
        &[
            FlagSpec::long_only("--dry-run", "Report what would be published"),
            FlagSpec::with_value(
                None,
                Some("--access"),
                ArgSpec::required(
                    "level",
                    "Package access",
                    ValueSource::Enum(&[
                        EnumValue::new("public", "Public package"),
                        EnumValue::new("restricted", "Private scoped package"),
                    ]),
                ),
                "Set access level",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "init",
        "Create a new package.json",
        &[FlagSpec::bool_flag(Some("-y"), Some("--yes"), "Accept defaults").common()],
    ),
    SubcommandSpec::simple(
        "list",
        "List installed packages",
        &[FlagSpec::with_value(
            None,
            Some("--depth"),
            ArgSpec::required("n", "Tree depth", ValueSource::Freeform),
            "Max display depth",
        )],
    )
    .with_aliases(&["ls"]),
    SubcommandSpec::simple("outdated", "Check for outdated packages", &[]),
];

const PNPM_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Run a script defined in package.json",
        &[],
        &[NPM_SCRIPT_REQ],
    ),
    SubcommandSpec::simple(
        "install",
        "Install all workspace dependencies",
        &[FlagSpec::long_only("--frozen-lockfile", "Fail if lockfile needs updates").common()],
    )
    .with_aliases(&["i"]),
    SubcommandSpec::with_args(
        "add",
        "Install packages into dependencies",
        &[
            FlagSpec::bool_flag(Some("-D"), Some("--save-dev"), "Save to devDependencies").common(),
            FlagSpec::bool_flag(Some("-g"), Some("--global"), "Install globally"),
            FlagSpec::bool_flag(
                Some("-w"),
                Some("--workspace-root"),
                "Add to workspace root",
            ),
        ],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove packages from dependencies",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    )
    .with_aliases(&["rm"]),
    SubcommandSpec::with_args(
        "exec",
        "Execute a command in scope of project",
        &[],
        &[ArgSpec::required("cmd", "Command", ValueSource::Freeform)],
    ),
    SubcommandSpec::with_args(
        "dlx",
        "Fetch and run a package without installing",
        &[],
        &[ArgSpec::required(
            "pkg",
            "Package command",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("test", "Run test script", &[]),
    SubcommandSpec::simple("update", "Update packages based on version ranges", &[]),
    SubcommandSpec::simple("list", "List installed packages", &[]).with_aliases(&["ls"]),
    SubcommandSpec::simple("audit", "Check for security issues", &[]),
];

const YARN_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Run a defined package.json script",
        &[],
        &[NPM_SCRIPT_REQ],
    ),
    SubcommandSpec::simple("install", "Install project dependencies", &[]),
    SubcommandSpec::with_args(
        "add",
        "Add dependencies to package.json",
        &[FlagSpec::bool_flag(Some("-D"), Some("--dev"), "Add to devDependencies").common()],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove dependencies",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("upgrade", "Upgrade packages to latest versions", &[]),
    SubcommandSpec::simple("test", "Run test script", &[]),
    SubcommandSpec::simple("build", "Run build script", &[]),
    SubcommandSpec::with_args(
        "dlx",
        "Run a package in a temporary environment",
        &[],
        &[ArgSpec::required(
            "cmd",
            "Package command",
            ValueSource::Freeform,
        )],
    ),
];

const BUN_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Run a file or package.json script",
        &[
            FlagSpec::long_only("--watch", "Automatically restart on file changes").common(),
            FlagSpec::long_only("--hot", "Hot-reload on file changes"),
        ],
        &[ArgSpec::required(
            "script-or-file",
            "Script name or TS/JS file",
            ValueSource::AnyOf(BUN_RUN_SOURCES),
        )],
    ),
    SubcommandSpec::simple(
        "install",
        "Install dependencies quickly",
        &[FlagSpec::long_only(
            "--frozen-lockfile",
            "Disallow lockfile changes",
        )],
    )
    .with_aliases(&["i"]),
    SubcommandSpec::with_args(
        "add",
        "Add packages to dependencies",
        &[
            FlagSpec::bool_flag(Some("-d"), Some("--dev"), "Add as devDependency").common(),
            FlagSpec::bool_flag(Some("-g"), Some("--global"), "Install globally"),
        ],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove packages from dependencies",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    )
    .with_aliases(&["rm"]),
    SubcommandSpec::with_args(
        "test",
        "Run unit tests with Bun's test runner",
        &[FlagSpec::long_only("--watch", "Watch and re-run tests").common()],
        &[ArgSpec::optional(
            "filter",
            "Test filter",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "build",
        "Bundle TypeScript/JavaScript files",
        &[
            FlagSpec::with_value(None, Some("--outdir"), DIR_REQ, "Output directory").common(),
            FlagSpec::long_only("--minify", "Minify output"),
        ],
        &[PATHS_OPT],
    ),
    SubcommandSpec::with_args(
        "x",
        "Execute a package binary (bunx)",
        &[],
        &[ArgSpec::required(
            "cmd",
            "Package command",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("init", "Scaffold a new Bun project", &[]),
    SubcommandSpec::simple("upgrade", "Upgrade Bun to the latest version", &[]),
];

const DENO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Run a JavaScript or TypeScript program",
        &[
            FlagSpec::bool_flag(Some("-A"), Some("--allow-all"), "Allow all permissions").common(),
            FlagSpec::long_only("--allow-net", "Allow network access"),
            FlagSpec::long_only("--allow-read", "Allow filesystem read"),
            FlagSpec::long_only("--watch", "Watch for file changes").common(),
        ],
        &[PATH_REQ],
    ),
    SubcommandSpec::with_args(
        "test",
        "Run tests",
        &[
            FlagSpec::bool_flag(Some("-A"), Some("--allow-all"), "Allow all permissions").common(),
            FlagSpec::long_only("--watch", "Watch mode"),
        ],
        &[PATHS_OPT],
    ),
    SubcommandSpec::with_args("check", "Type-check dependencies", &[], &[PATHS_OPT]),
    SubcommandSpec::simple(
        "fmt",
        "Format source files",
        &[FlagSpec::long_only(
            "--check",
            "Check formatting without writing",
        )],
    ),
    SubcommandSpec::simple("lint", "Lint source files", &[]),
    SubcommandSpec::with_args(
        "task",
        "Run a task defined in deno.json",
        &[],
        &[ArgSpec::optional(
            "task",
            "Task name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "add",
        "Add dependencies",
        &[],
        &[ArgSpec::variadic(
            "pkg",
            "Package specifier(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "compile",
        "Compile script into self-contained executable",
        &[],
    ),
    SubcommandSpec::simple("upgrade", "Upgrade Deno executable", &[]),
];

// ---------------------------------------------------------------------------
// Python (`python`, `pip`, `uv`, `pytest`) & Go
// ---------------------------------------------------------------------------

const PIP_INSTALL_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-e"),
        Some("--editable"),
        ArgSpec::required("path", "Editable project path", ValueSource::PATH_ANY),
        "Install a project in editable mode",
    )
    .common(),
    FlagSpec::with_value(
        Some("-r"),
        Some("--requirement"),
        ArgSpec::required(
            "requirements",
            "Requirements file path",
            ValueSource::PATH_ANY,
        ),
        "Install from requirements file",
    )
    .common()
    .repeatable(),
    FlagSpec::bool_flag(
        Some("-U"),
        Some("--upgrade"),
        "Upgrade packages to newest available version",
    )
    .common(),
    FlagSpec::long_only("--no-deps", "Don't install package dependencies"),
    FlagSpec::long_only("--no-cache-dir", "Disable the cache"),
    FlagSpec::long_only("--pre", "Include pre-release and development versions"),
    FlagSpec::long_only("--user", "Install to Python user install directory"),
    FlagSpec::with_value(
        Some("-c"),
        Some("--constraint"),
        ArgSpec::required("file", "Constraints file", ValueSource::PATH_ANY),
        "Constrain versions using file",
    ),
    FlagSpec::long_only(
        "--break-system-packages",
        "Allow modifying externally managed Python env",
    ),
];

const PIP_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install Python packages",
        PIP_INSTALL_FLAGS,
        &[ArgSpec::variadic(
            "package",
            "Package specifier(s)",
            false,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall Python packages",
        &[
            FlagSpec::bool_flag(Some("-y"), Some("--yes"), "Don't ask for confirmation").common(),
            FlagSpec::with_value(
                Some("-r"),
                Some("--requirement"),
                PATH_REQ,
                "Uninstall packages listed in file",
            ),
        ],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            false,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "list",
        "List installed packages",
        &[
            FlagSpec::long_only("--outdated", "List outdated packages").common(),
            FlagSpec::with_value(
                None,
                Some("--format"),
                ArgSpec::required(
                    "format",
                    "Output format",
                    ValueSource::Enum(PIP_FORMAT_ENUM),
                ),
                "Output format",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "freeze",
        "Output installed packages in requirements format",
        &[],
    ),
    SubcommandSpec::with_args(
        "show",
        "Show information about installed packages",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
];

const UV_PIP_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install packages into current environment",
        PIP_INSTALL_FLAGS,
        &[ArgSpec::variadic(
            "package",
            "Package(s)",
            false,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall packages",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("list", "List installed packages", &[]),
    SubcommandSpec::simple("freeze", "List installed packages in freeze format", &[]),
    SubcommandSpec::with_args(
        "compile",
        "Compile requirements.in into pinned lockfile",
        &[FlagSpec::with_value(
            Some("-o"),
            Some("--output-file"),
            PATH_REQ,
            "Output requirements file",
        )
        .common()],
        &[PATH_REQ],
    ),
    SubcommandSpec::with_args(
        "sync",
        "Sync environment with a requirements file",
        &[],
        &[PATH_REQ],
    ),
];

const UV_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Run a command or script in project environment",
        &[FlagSpec::with_value(
            None,
            Some("--with"),
            ArgSpec::required("pkg", "Extra dependency", ValueSource::Freeform),
            "Run with extra packages",
        )
        .repeatable()],
        &[ArgSpec::required(
            "command",
            "Script or command",
            ValueSource::PATH_ANY,
        )],
    ),
    SubcommandSpec::simple(
        "sync",
        "Update project environment from lockfile",
        &[
            FlagSpec::long_only("--frozen", "Sync without updating lockfile"),
            FlagSpec::long_only("--all-extras", "Include all optional extras"),
        ],
    ),
    SubcommandSpec::with_args(
        "add",
        "Add dependencies to pyproject.toml",
        &[FlagSpec::long_only("--dev", "Add to dev dependency group").common()],
        &[ArgSpec::variadic(
            "package",
            "Package(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "remove",
        "Remove dependencies from pyproject.toml",
        &[],
        &[ArgSpec::variadic(
            "package",
            "Package(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "lock",
        "Update project lockfile (uv.lock)",
        &[FlagSpec::long_only("--upgrade", "Allow package upgrades")],
    ),
    SubcommandSpec::simple("init", "Create a new Python project", &[]),
    SubcommandSpec::with_args(
        "venv",
        "Create a virtual environment",
        &[FlagSpec::with_value(
            Some("-p"),
            Some("--python"),
            ArgSpec::required("version", "Python version/path", ValueSource::Freeform),
            "Python interpreter",
        )
        .common()],
        &[DIR_OPT],
    ),
    SubcommandSpec::with_nested(
        "pip",
        "Manage Python packages with pip-compatible interface",
        &[],
        UV_PIP_SUBCOMMANDS,
    ),
    SubcommandSpec::simple("python", "Manage Python installations", &[]),
    SubcommandSpec::simple(
        "tool",
        "Run and install commands provided by Python packages",
        &[],
    ),
];

const GO_MOD_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "init",
        "Initialize new module in current directory",
        &[],
        &[ArgSpec::optional(
            "module-path",
            "Go module path",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("tidy", "Add missing and remove unused modules", &[]),
    SubcommandSpec::simple("download", "Download modules to local cache", &[]),
    SubcommandSpec::simple("vendor", "Make vendored copy of dependencies", &[]),
    SubcommandSpec::simple("verify", "Verify dependencies have expected content", &[]),
];

const GO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "build",
        "Compile packages and dependencies",
        &[
            FlagSpec::with_value(Some("-o"), None, PATH_REQ, "Output binary path").common(),
            FlagSpec::short_only("-race", "Enable data race detector"),
            FlagSpec::short_only("-v", "Print package names as compiled"),
        ],
        &[PATHS_OPT],
    ),
    SubcommandSpec::with_args(
        "run",
        "Compile and run Go program",
        &[FlagSpec::short_only("-race", "Enable data race detector")],
        &[ArgSpec::required(
            "package",
            "Go file or package",
            ValueSource::PATH_ANY,
        )],
    ),
    SubcommandSpec::with_args(
        "test",
        "Run Go unit tests and benchmarks",
        &[
            FlagSpec::short_only("-v", "Verbose test output").common(),
            FlagSpec::with_value(
                Some("-run"),
                None,
                ArgSpec::required("regex", "Test name regex", ValueSource::Freeform),
                "Run only tests matching regex",
            )
            .common(),
            FlagSpec::short_only("-race", "Enable data race detector").common(),
            FlagSpec::with_value(
                Some("-count"),
                None,
                ArgSpec::required("n", "Run count (1 disables cache)", ValueSource::Freeform),
                "Run each test N times",
            ),
            FlagSpec::short_only("-cover", "Enable coverage analysis"),
            FlagSpec::with_value(
                Some("-bench"),
                None,
                ArgSpec::required("regex", "Benchmark regex", ValueSource::Freeform),
                "Run benchmarks matching regex",
            ),
        ],
        &[PATHS_OPT],
    ),
    SubcommandSpec::with_nested("mod", "Module maintenance", &[], GO_MOD_SUBCOMMANDS),
    SubcommandSpec::with_args(
        "get",
        "Add or update module dependencies",
        &[FlagSpec::short_only("-u", "Update modules providing packages").common()],
        &[ArgSpec::variadic(
            "package",
            "Package/module path",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "vet",
        "Report likely mistakes in Go packages",
        &[],
        &[PATHS_OPT],
    ),
    SubcommandSpec::with_args("fmt", "Format Go package sources", &[], &[PATHS_OPT]),
];

// ---------------------------------------------------------------------------
// Tmux & Dotnet
// ---------------------------------------------------------------------------

const TMUX_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "new-session",
        "Create a new tmux session",
        &[
            FlagSpec::with_value(
                Some("-s"),
                None,
                ArgSpec::required("name", "Session name", ValueSource::Freeform),
                "Session name",
            )
            .common(),
            FlagSpec::short_only("-d", "Start detached"),
            FlagSpec::short_only("-A", "Attach if session already exists"),
        ],
    )
    .with_aliases(&["new"]),
    SubcommandSpec::simple(
        "attach-session",
        "Attach to an existing session",
        &[
            FlagSpec::with_value(
                Some("-t"),
                None,
                ArgSpec::required("target", "Target session", ValueSource::Freeform),
                "Target session name",
            )
            .common(),
            FlagSpec::short_only("-d", "Detach other clients"),
        ],
    )
    .with_aliases(&["attach", "a"]),
    SubcommandSpec::simple("list-sessions", "List all active tmux sessions", &[])
        .with_aliases(&["ls"]),
    SubcommandSpec::simple(
        "kill-session",
        "Destroy a specific session",
        &[FlagSpec::with_value(
            Some("-t"),
            None,
            ArgSpec::required("target", "Target session", ValueSource::Freeform),
            "Target session name",
        )
        .common()],
    ),
    SubcommandSpec::simple("kill-server", "Kill the tmux server and all sessions", &[]),
    SubcommandSpec::simple("detach-client", "Detach the current client", &[])
        .with_aliases(&["detach"]),
    SubcommandSpec::simple(
        "split-window",
        "Split pane vertically or horizontally",
        &[
            FlagSpec::short_only("-h", "Split horizontally (side-by-side)").common(),
            FlagSpec::short_only("-v", "Split vertically (top/bottom)").common(),
        ],
    ),
    SubcommandSpec::simple(
        "new-window",
        "Create a new window",
        &[FlagSpec::with_value(
            Some("-n"),
            None,
            ArgSpec::required("name", "Window name", ValueSource::Freeform),
            "Name of new window",
        )],
    ),
    SubcommandSpec::with_args(
        "source-file",
        "Reload tmux configuration file",
        &[],
        &[PATH_REQ],
    ),
];

const DOTNET_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "build",
        "Build a .NET project and its dependencies",
        &[FlagSpec::with_value(
            Some("-c"),
            Some("--configuration"),
            ArgSpec::required(
                "cfg",
                "Build configuration",
                ValueSource::Enum(&[
                    EnumValue::new("Debug", "Debug build"),
                    EnumValue::new("Release", "Release build"),
                ]),
            ),
            "Build configuration",
        )
        .common()],
    ),
    SubcommandSpec::simple(
        "run",
        "Build and run a .NET project",
        &[
            FlagSpec::with_value(Some("-p"), Some("--project"), PATH_REQ, "Project file path")
                .common(),
        ],
    ),
    SubcommandSpec::simple(
        "test",
        "Run unit tests using configured test runner",
        &[FlagSpec::with_value(
            None,
            Some("--filter"),
            ArgSpec::required("expr", "Test filter expression", ValueSource::Freeform),
            "Filter tests to run",
        )
        .common()],
    ),
    SubcommandSpec::simple(
        "new",
        "Create a new .NET project or file from template",
        &[],
    ),
    SubcommandSpec::simple("add", "Add a package or project reference", &[]),
    SubcommandSpec::simple("remove", "Remove a package or project reference", &[]),
    SubcommandSpec::simple("restore", "Restore NuGet dependencies", &[]),
    SubcommandSpec::simple("publish", "Publish .NET application for deployment", &[]),
    SubcommandSpec::simple("clean", "Clean build outputs", &[]),
    SubcommandSpec::simple(
        "watch",
        "Start a file watcher that runs dotnet commands",
        &[],
    ),
];

// ---------------------------------------------------------------------------
// Exported Developer Tools Catalog
// ---------------------------------------------------------------------------

pub static SPECS: &[CommandSpec] = &[
    CommandSpec::new("git", "Distributed version control system")
        .with_aliases(&["g"])
        .with_flags(GIT_GLOBAL_FLAGS)
        .with_subcommands(GIT_SUBCOMMANDS),
    CommandSpec::new("gh", "GitHub official command-line tool").with_subcommands(GH_SUBCOMMANDS),
    CommandSpec::new("cargo", "Rust package manager and build system")
        .with_flags(&[
            FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Use verbose output").repeatable(),
            FlagSpec::bool_flag(
                Some("-q"),
                Some("--quiet"),
                "Do not print cargo log messages",
            ),
            FlagSpec::long_only("--offline", "Run without accessing the network"),
            FlagSpec::long_only("--locked", "Assert that Cargo.lock will remain unchanged"),
            FlagSpec::long_only("--frozen", "Equivalent to --locked --offline"),
            FlagSpec::with_value(
                None,
                Some("--color"),
                ArgSpec::required("when", "Color mode", ValueSource::Enum(COLOR_AUTO_ENUM)),
                "Coloring mode",
            ),
        ])
        .with_subcommands(CARGO_SUBCOMMANDS),
    CommandSpec::new("rustup", "Rust toolchain installer and manager")
        .with_subcommands(RUSTUP_SUBCOMMANDS),
    CommandSpec::new("npm", "Node.js package manager").with_subcommands(NPM_SUBCOMMANDS),
    CommandSpec::new("pnpm", "Fast, disk space efficient Node.js package manager")
        .with_flags(&[FlagSpec::with_value(
            Some("-F"),
            Some("--filter"),
            ArgSpec::required(
                "selector",
                "Workspace package filter",
                ValueSource::Freeform,
            ),
            "Filter workspace packages",
        )
        .common()])
        .with_subcommands(PNPM_SUBCOMMANDS),
    CommandSpec::new("yarn", "Yarn JavaScript package manager").with_subcommands(YARN_SUBCOMMANDS),
    CommandSpec::new(
        "bun",
        "Fast all-in-one JavaScript/TypeScript runtime & toolkit",
    )
    .with_subcommands(BUN_SUBCOMMANDS),
    CommandSpec::new("npx", "Execute binaries from local or remote npm packages")
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-y"),
                Some("--yes"),
                "Automatically accept package download",
            )
            .common(),
            FlagSpec::with_value(
                Some("-p"),
                Some("--package"),
                ArgSpec::required("pkg", "Package to provide binary", ValueSource::Freeform),
                "Define package(s) to install",
            )
            .repeatable(),
            FlagSpec::long_only("--no-install", "Fail if binary is not already installed"),
        ])
        .with_args(&[ArgSpec::required(
            "command",
            "Package binary to execute",
            ValueSource::Freeform,
        )]),
    CommandSpec::new("node", "Node.js JavaScript runtime")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-e"),
                Some("--eval"),
                ArgSpec::required("code", "JavaScript expression", ValueSource::Freeform),
                "Evaluate script string",
            )
            .common(),
            FlagSpec::with_value(
                Some("-p"),
                Some("--print"),
                ArgSpec::required("code", "JavaScript expression", ValueSource::Freeform),
                "Evaluate script and print result",
            ),
            FlagSpec::long_only("--watch", "Watch mode — restart on imported file change").common(),
            FlagSpec::long_only("--inspect", "Activate inspector debugger"),
            FlagSpec::with_value(
                None,
                Some("--env-file"),
                PATH_REQ,
                "Load environment variables from .env file",
            ),
            FlagSpec::bool_flag(Some("-v"), Some("--version"), "Print Node.js version"),
        ])
        .with_args(&[ArgSpec::optional(
            "script",
            "JavaScript/TypeScript file",
            ValueSource::path_with_extensions(&["js", "mjs", "cjs", "ts"]),
        )]),
    CommandSpec::new("deno", "Secure runtime for JavaScript and TypeScript")
        .with_subcommands(DENO_SUBCOMMANDS),
    CommandSpec::new("python", "Python interpreter")
        .with_aliases(&["python3", "py"])
        .with_flags(&[
            FlagSpec::with_value(
                Some("-m"),
                None,
                ArgSpec::required(
                    "module",
                    "Library module name (e.g. venv, http.server)",
                    ValueSource::Freeform,
                ),
                "Run library module as a script",
            )
            .common(),
            FlagSpec::with_value(
                Some("-c"),
                None,
                ArgSpec::required("code", "Python code string", ValueSource::Freeform),
                "Execute Python code passed as string",
            )
            .common(),
            FlagSpec::short_only("-i", "Enter interactive REPL after running script"),
            FlagSpec::short_only("-u", "Force stdout and stderr streams to be unbuffered"),
            FlagSpec::bool_flag(Some("-V"), Some("--version"), "Print Python version"),
        ])
        .with_args(&[ArgSpec::optional(
            "script",
            "Python script file",
            ValueSource::path_with_extensions(&["py"]),
        )]),
    CommandSpec::new("pip", "Python package installer")
        .with_aliases(&["pip3"])
        .with_subcommands(PIP_SUBCOMMANDS),
    CommandSpec::new("uv", "Extremely fast Python package and project manager")
        .with_subcommands(UV_SUBCOMMANDS),
    CommandSpec::new("pytest", "Python testing framework")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-k"),
                None,
                ArgSpec::required("expr", "Keyword filter expression", ValueSource::Freeform),
                "Only run tests matching expression",
            )
            .common(),
            FlagSpec::with_value(
                Some("-m"),
                None,
                ArgSpec::required("marker", "Marker expression", ValueSource::Freeform),
                "Only run tests matching mark expression",
            )
            .common(),
            FlagSpec::bool_flag(Some("-v"), Some("--verbose"), "Increase verbosity").common(),
            FlagSpec::short_only("-s", "Disable output capturing (show print statements)").common(),
            FlagSpec::bool_flag(
                Some("-x"),
                Some("--exitfirst"),
                "Exit instantly on first error or failed test",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--maxfail"),
                ArgSpec::required("n", "Max failures", ValueSource::Freeform),
                "Exit after first N failures",
            ),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Decrease verbosity"),
            FlagSpec::bool_flag(
                None,
                Some("--lf"),
                "Re-run only the tests that failed last time",
            ),
            FlagSpec::with_value(
                None,
                Some("--tb"),
                ArgSpec::required(
                    "style",
                    "Traceback print mode",
                    ValueSource::Enum(PYTEST_TB_ENUM),
                ),
                "Traceback print mode",
            ),
            FlagSpec::long_only("--pdb", "Start Python debugger on errors"),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("go", "Go programming language toolchain").with_subcommands(GO_SUBCOMMANDS),
    CommandSpec::new("make", "GNU Make build automation runner")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-j"),
                Some("--jobs"),
                ArgSpec::required("n", "Parallel jobs", ValueSource::Freeform),
                "Allow N jobs at once",
            )
            .common(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                PATH_REQ,
                "Read specified Makefile",
            )
            .common(),
            FlagSpec::with_value(
                Some("-C"),
                Some("--directory"),
                DIR_REQ,
                "Change to directory before reading Makefile",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--dry-run"),
                "Print commands without executing them",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-B"),
                Some("--always-make"),
                "Unconditionally make all targets",
            ),
            FlagSpec::bool_flag(
                Some("-k"),
                Some("--keep-going"),
                "Keep going when some targets can't be made",
            ),
        ])
        .with_args(&[ArgSpec::variadic(
            "target",
            "Makefile target(s)",
            false,
            ValueSource::Dynamic(DynamicProviderKind::MakeTargets),
        )]),
    CommandSpec::new("just", "Modern command runner for project recipes")
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-l"),
                Some("--list"),
                "List available recipes and their arguments",
            )
            .common(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--justfile"),
                PATH_REQ,
                "Use alternate justfile",
            ),
            FlagSpec::with_value(
                Some("-d"),
                Some("--working-directory"),
                DIR_REQ,
                "Use specified working directory",
            ),
            FlagSpec::bool_flag(
                Some("-n"),
                Some("--dry-run"),
                "Print what just would do without running",
            ),
            FlagSpec::long_only("--choose", "Select recipe(s) interactively"),
            FlagSpec::with_value(
                Some("-s"),
                Some("--show"),
                ArgSpec::required(
                    "recipe",
                    "Recipe name",
                    ValueSource::Dynamic(DynamicProviderKind::JustRecipes),
                ),
                "Show details about a recipe",
            ),
        ])
        .with_args(&[ArgSpec::variadic(
            "recipe",
            "Justfile recipe(s)",
            false,
            ValueSource::Dynamic(DynamicProviderKind::JustRecipes),
        )]),
    CommandSpec::new("cmake", "Cross-platform build system generator")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-S"),
                None,
                DIR_REQ,
                "Explicitly specify source directory",
            )
            .common(),
            FlagSpec::with_value(
                Some("-B"),
                None,
                DIR_REQ,
                "Explicitly specify build directory",
            )
            .common(),
            FlagSpec::with_value(
                Some("-G"),
                None,
                ArgSpec::required(
                    "generator",
                    "Build system generator",
                    ValueSource::Enum(CMAKE_GENERATOR_ENUM),
                ),
                "Specify build system generator",
            )
            .common(),
            FlagSpec::with_value(
                Some("-D"),
                None,
                ArgSpec::required("var=val", "CMake cache entry", ValueSource::Freeform),
                "Create or update a CMake cache entry",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--build"),
                DIR_REQ,
                "Build a CMake-generated project tree",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--install"),
                DIR_REQ,
                "Install a CMake-generated project",
            ),
            FlagSpec::with_value(
                None,
                Some("--target"),
                ArgSpec::required("target", "Build target", ValueSource::Freeform),
                "Build specific target(s)",
            ),
            FlagSpec::with_value(
                None,
                Some("--config"),
                ArgSpec::required(
                    "cfg",
                    "Multi-config build type",
                    ValueSource::Enum(CMAKE_CONFIG_ENUM),
                ),
                "Configuration for multi-configuration tools",
            ),
            FlagSpec::with_value(
                Some("-j"),
                Some("--parallel"),
                ArgSpec::required("n", "Parallel jobs", ValueSource::Freeform),
                "Build in parallel using N jobs",
            ),
        ])
        .with_args(&[DIR_OPT]),
    CommandSpec::new("tmux", "Terminal multiplexer")
        .with_platform(PlatformFilter::UNIX)
        .with_subcommands(TMUX_SUBCOMMANDS),
    CommandSpec::new("vim", "Vi IMproved / Neovim modal text editor")
        .with_aliases(&["nvim", "vi"])
        .with_flags(&[
            FlagSpec::short_only("-R", "Read-only mode"),
            FlagSpec::with_value(Some("-u"), None, PATH_REQ, "Use alternate init/vimrc file"),
            FlagSpec::short_only("-o", "Open files in horizontal splits"),
            FlagSpec::short_only("-O", "Open files in vertical splits"),
            FlagSpec::short_only("-p", "Open files in separate tabs"),
            FlagSpec::short_only("-d", "Start in diff mode"),
            FlagSpec::long_only("--clean", "Start with default config without plugins"),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("code", "Visual Studio Code editor CLI")
        .with_aliases(&["code-insiders", "codium"])
        .with_flags(&[
            FlagSpec::bool_flag(
                Some("-r"),
                Some("--reuse-window"),
                "Open files/folder in already opened window",
            )
            .common(),
            FlagSpec::bool_flag(Some("-n"), Some("--new-window"), "Force open a new window")
                .common(),
            FlagSpec::bool_flag(
                Some("-d"),
                Some("--diff"),
                "Compare two files with each other",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-g"),
                Some("--goto"),
                "Open file at path:line[:character]",
            ),
            FlagSpec::bool_flag(
                Some("-w"),
                Some("--wait"),
                "Wait for files to be closed before returning",
            ),
            FlagSpec::with_value(
                None,
                Some("--install-extension"),
                ArgSpec::required("ext-id", "Extension ID or VSIX", ValueSource::Freeform),
                "Install or update an extension",
            ),
            FlagSpec::long_only("--list-extensions", "List installed extensions"),
        ])
        .with_args(&[PATHS_OPT]),
    CommandSpec::new("psql", "PostgreSQL interactive terminal client")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-h"),
                Some("--host"),
                ArgSpec::required("host", "Database server host", ValueSource::Freeform),
                "Database server host or socket directory",
            )
            .common(),
            FlagSpec::with_value(
                Some("-p"),
                Some("--port"),
                ArgSpec::required("port", "Server port (default 5432)", ValueSource::Freeform),
                "Database server port",
            )
            .common(),
            FlagSpec::with_value(
                Some("-U"),
                Some("--username"),
                ArgSpec::required("user", "Database role name", ValueSource::Freeform),
                "Database user name",
            )
            .common(),
            FlagSpec::with_value(
                Some("-d"),
                Some("--dbname"),
                ArgSpec::required(
                    "dbname",
                    "Database name or connection URI",
                    ValueSource::Freeform,
                ),
                "Database name to connect to",
            )
            .common(),
            FlagSpec::with_value(
                Some("-c"),
                Some("--command"),
                ArgSpec::required("sql", "Single SQL command", ValueSource::Freeform),
                "Run only single SQL command and exit",
            )
            .common(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                PATH_REQ,
                "Execute SQL commands from file and exit",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-l"),
                Some("--list"),
                "List available databases and exit",
            ),
            FlagSpec::bool_flag(Some("-W"), Some("--password"), "Force password prompt"),
            FlagSpec::bool_flag(Some("-t"), Some("--tuples-only"), "Print rows only"),
        ])
        .with_args(&[ArgSpec::optional(
            "dbname",
            "Database name or postgres:// URI",
            ValueSource::Freeform,
        )]),
    CommandSpec::new("sqlite3", "SQLite 3 interactive command-line database tool")
        .with_flags(&[
            FlagSpec::short_only("-readonly", "Open database in read-only mode").common(),
            FlagSpec::short_only("-header", "Turn column headers on").common(),
            FlagSpec::short_only("-column", "Set output mode to aligned columns").common(),
            FlagSpec::short_only("-csv", "Set output mode to CSV"),
            FlagSpec::short_only("-json", "Set output mode to JSON"),
            FlagSpec::short_only("-box", "Set output mode to Unicode box table"),
            FlagSpec::with_value(
                Some("-cmd"),
                None,
                ArgSpec::required("command", "SQL or dot-command", ValueSource::Freeform),
                "Run command before reading stdin",
            ),
            FlagSpec::with_value(
                Some("-init"),
                None,
                PATH_REQ,
                "Read/process initialization file",
            ),
        ])
        .with_args(&[ArgSpec::optional(
            "database",
            "SQLite database file",
            ValueSource::path_with_extensions(&["db", "sqlite", "sqlite3"]),
        )]),
    CommandSpec::new("redis-cli", "Redis interactive command-line client")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-h"),
                None,
                ArgSpec::required("host", "Server hostname", ValueSource::Freeform),
                "Server hostname (default 127.0.0.1)",
            )
            .common(),
            FlagSpec::with_value(
                Some("-p"),
                None,
                ArgSpec::required("port", "Server port (default 6379)", ValueSource::Freeform),
                "Server port",
            )
            .common(),
            FlagSpec::with_value(
                Some("-a"),
                None,
                ArgSpec::required("password", "Redis AUTH password", ValueSource::Freeform),
                "Password to use when connecting",
            ),
            FlagSpec::with_value(
                Some("-n"),
                None,
                ArgSpec::required("db", "Database index number", ValueSource::Freeform),
                "Database number",
            )
            .common(),
            FlagSpec::with_value(
                Some("-u"),
                None,
                ArgSpec::required("uri", "redis:// connection URI", ValueSource::Freeform),
                "Server connection URI",
            )
            .common(),
            FlagSpec::long_only("--tls", "Establish a secure TLS connection"),
            FlagSpec::long_only("--scan", "List all keys using SCAN command"),
            FlagSpec::with_value(
                None,
                Some("--pattern"),
                ArgSpec::required("pattern", "Key glob pattern", ValueSource::Freeform),
                "Keys pattern when using --scan",
            ),
            FlagSpec::long_only("--stat", "Print rolling stats about server"),
            FlagSpec::short_only(
                "-c",
                "Enable cluster mode (follow -ASK and -MOVED redirects)",
            ),
        ])
        .with_args(&[ArgSpec::variadic(
            "command",
            "Redis command and arguments",
            false,
            ValueSource::Freeform,
        )]),
    CommandSpec::new("dotnet", ".NET SDK CLI").with_subcommands(DOTNET_SUBCOMMANDS),
];
