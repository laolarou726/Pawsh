//! Static zero-allocation CLI command, subcommand, and flag specification catalog.
//!
//! Covers core developer, container, Kubernetes, Rust/JS/Go/Python, SSH/file-transfer,
//! systemd, and Unix CLI utilities with nested subcommands and argument hints.

/// Specification for a single short/long CLI option flag.
#[derive(Clone, Copy, Debug)]
pub struct FlagSpec {
    pub short: Option<&'static str>,
    pub long: Option<&'static str>,
    pub arg_hint: Option<&'static str>,
    pub description: &'static str,
}

impl FlagSpec {
    pub const fn new(
        short: Option<&'static str>,
        long: Option<&'static str>,
        arg_hint: Option<&'static str>,
        description: &'static str,
    ) -> Self {
        Self {
            short,
            long,
            arg_hint,
            description,
        }
    }

    pub const fn long_only(long: &'static str, description: &'static str) -> Self {
        Self::new(None, Some(long), None, description)
    }

    pub const fn short_only(short: &'static str, description: &'static str) -> Self {
        Self::new(Some(short), None, None, description)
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
}

/// Specification for a CLI subcommand (supports recursive nested subcommands such as `git stash pop`
/// or `docker compose up`).
#[derive(Clone, Copy, Debug)]
pub struct SubcommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub expects_path: bool,
    pub flags: &'static [FlagSpec],
    pub subcommands: &'static [SubcommandSpec],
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
            expects_path: false,
            flags,
            subcommands: &[],
        }
    }

    pub const fn simple_with_path(
        name: &'static str,
        description: &'static str,
        flags: &'static [FlagSpec],
    ) -> Self {
        Self {
            name,
            aliases: &[],
            description,
            expects_path: true,
            flags,
            subcommands: &[],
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
            expects_path: false,
            flags,
            subcommands,
        }
    }

    #[inline]
    pub fn matches_token(&self, token: &str) -> bool {
        self.name == token || self.aliases.contains(&token)
    }
}

/// Specification for a top-level executable command.
#[derive(Clone, Copy, Debug)]
pub struct CliCommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub expects_path: bool,
    pub flags: &'static [FlagSpec],
    pub subcommands: &'static [SubcommandSpec],
}

const fn cmd(
    name: &'static str,
    description: &'static str,
    expects_path: bool,
    flags: &'static [FlagSpec],
    subcommands: &'static [SubcommandSpec],
) -> CliCommandSpec {
    CliCommandSpec {
        name,
        aliases: &[],
        description,
        expects_path,
        flags,
        subcommands,
    }
}

// ---------------------------------------------------------------------------
// Git
// ---------------------------------------------------------------------------

const GIT_STASH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "push",
        "Save local modifications to a new stash entry",
        &[
            FlagSpec::new(
                Some("-m"),
                Some("--message"),
                Some("<msg>"),
                "Stash description",
            ),
            FlagSpec::new(
                Some("-u"),
                Some("--include-untracked"),
                None,
                "Include untracked files",
            ),
            FlagSpec::new(
                Some("-p"),
                Some("--patch"),
                None,
                "Interactively select hunks",
            ),
            FlagSpec::new(
                Some("-k"),
                Some("--keep-index"),
                None,
                "Keep staged changes intact",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "pop",
        "Apply the latest stash and remove it from stash list",
        &[],
    ),
    SubcommandSpec::simple("apply", "Apply a stash entry without dropping it", &[]),
    SubcommandSpec::simple("list", "List all saved stash entries", &[]),
    SubcommandSpec::simple("drop", "Remove a single stash entry", &[]),
    SubcommandSpec::simple(
        "show",
        "Show changes recorded in a stash entry",
        &[FlagSpec::new(
            Some("-p"),
            Some("--patch"),
            None,
            "Show full diff patch",
        )],
    ),
    SubcommandSpec::simple("clear", "Remove all stash entries", &[]),
];

const GIT_REMOTE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("add", "Add a new remote repository", &[]),
    SubcommandSpec::simple("remove", "Remove a configured remote", &[]),
    SubcommandSpec::simple("rename", "Rename an existing remote", &[]),
    SubcommandSpec::simple("set-url", "Change the URL of a remote", &[]),
    SubcommandSpec::simple("show", "Show detailed information about a remote", &[]),
    SubcommandSpec::simple("prune", "Delete stale remote-tracking branches", &[]),
];

const GIT_WORKTREE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "add",
        "Create a linked working tree",
        &[FlagSpec::new(
            Some("-b"),
            None,
            Some("<branch>"),
            "Create a new branch",
        )],
    ),
    SubcommandSpec::simple("list", "List details of each working tree", &[]),
    SubcommandSpec::simple(
        "remove",
        "Remove a working tree",
        &[FlagSpec::new(
            Some("-f"),
            Some("--force"),
            None,
            "Force removal",
        )],
    ),
    SubcommandSpec::simple("prune", "Prune stale working tree information", &[]),
];

const GIT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "status",
        "Show the working tree status",
        &[
            FlagSpec::new(
                Some("-s"),
                Some("--short"),
                None,
                "Give output in short format",
            ),
            FlagSpec::new(
                Some("-b"),
                Some("--branch"),
                None,
                "Show branch and tracking info",
            ),
            FlagSpec::long_only("--ignored", "Show ignored files"),
            FlagSpec::long_only("--porcelain", "Machine-readable output"),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "add",
        "Add file contents to the staging index",
        &[
            FlagSpec::new(
                Some("-A"),
                Some("--all"),
                None,
                "Stage all modified, new, and deleted files",
            ),
            FlagSpec::new(
                Some("-p"),
                Some("--patch"),
                None,
                "Interactively stage hunks",
            ),
            FlagSpec::new(
                Some("-u"),
                Some("--update"),
                None,
                "Update tracked files only",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--dry-run"),
                None,
                "Don't actually add files",
            ),
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Allow adding ignored files",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "commit",
        "Record staged changes to the repository",
        &[
            FlagSpec::new(
                Some("-m"),
                Some("--message"),
                Some("<msg>"),
                "Commit message",
            ),
            FlagSpec::new(
                Some("-a"),
                Some("--all"),
                None,
                "Stage all modified tracked files",
            ),
            FlagSpec::long_only("--amend", "Amend the previous commit"),
            FlagSpec::long_only("--no-edit", "Use previous commit message without editor"),
            FlagSpec::long_only("--no-verify", "Bypass pre-commit and commit-msg hooks"),
            FlagSpec::new(Some("-S"), Some("--gpg-sign"), None, "GPG-sign commit"),
            FlagSpec::new(
                Some("-s"),
                Some("--signoff"),
                None,
                "Add Signed-off-by trailer",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "push",
        "Update remote refs along with associated objects",
        &[
            FlagSpec::new(
                Some("-u"),
                Some("--set-upstream"),
                None,
                "Set upstream tracking reference",
            ),
            FlagSpec::long_only(
                "--force-with-lease",
                "Safely force push if remote unchanged",
            ),
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Force update remote refs",
            ),
            FlagSpec::long_only("--tags", "Push all tags"),
            FlagSpec::long_only("--delete", "Delete matching remote branches"),
            FlagSpec::new(
                Some("-n"),
                Some("--dry-run"),
                None,
                "Simulate push without sending",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "pull",
        "Fetch from and integrate with another repository or local branch",
        &[
            FlagSpec::new(
                Some("-r"),
                Some("--rebase"),
                None,
                "Rebase current branch on top of upstream",
            ),
            FlagSpec::long_only(
                "--ff-only",
                "Refuse to merge unless fast-forward is possible",
            ),
            FlagSpec::long_only("--autostash", "Stash local changes before pull and reapply"),
            FlagSpec::long_only("--prune", "Remove stale remote-tracking references"),
        ],
    ),
    SubcommandSpec::simple(
        "fetch",
        "Download objects and refs from another repository",
        &[
            FlagSpec::long_only("--all", "Fetch all remotes"),
            FlagSpec::new(
                Some("-p"),
                Some("--prune"),
                None,
                "Remove deleted remote branches",
            ),
            FlagSpec::new(Some("-t"), Some("--tags"), None, "Fetch all tags"),
            FlagSpec::new(
                None,
                Some("--depth"),
                Some("<n>"),
                "Limit fetching to specified commits",
            ),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "checkout",
        "Switch branches or restore working tree files",
        &[
            FlagSpec::new(
                Some("-b"),
                None,
                Some("<branch>"),
                "Create and switch to a new branch",
            ),
            FlagSpec::new(
                Some("-B"),
                None,
                Some("<branch>"),
                "Create or reset branch and switch",
            ),
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Discard local modifications",
            ),
            FlagSpec::new(
                Some("-t"),
                Some("--track"),
                None,
                "Set up upstream tracking",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "switch",
        "Switch branches safely",
        &[
            FlagSpec::new(
                Some("-c"),
                Some("--create"),
                Some("<branch>"),
                "Create and switch to a new branch",
            ),
            FlagSpec::new(
                Some("-C"),
                Some("--force-create"),
                Some("<branch>"),
                "Reset or create branch",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--detach"),
                None,
                "Switch to detached HEAD",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "branch",
        "List, create, or delete branches",
        &[
            FlagSpec::new(
                Some("-a"),
                Some("--all"),
                None,
                "List local and remote branches",
            ),
            FlagSpec::new(
                Some("-r"),
                Some("--remotes"),
                None,
                "List remote-tracking branches",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--delete"),
                Some("<branch>"),
                "Delete a merged branch",
            ),
            FlagSpec::new(Some("-D"), None, Some("<branch>"), "Force delete a branch"),
            FlagSpec::new(
                Some("-m"),
                Some("--move"),
                Some("<name>"),
                "Rename a branch",
            ),
            FlagSpec::new(
                Some("-v"),
                Some("--verbose"),
                None,
                "Show commit hash and subject",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "merge",
        "Join two or more development histories together",
        &[
            FlagSpec::long_only("--no-ff", "Always create a merge commit"),
            FlagSpec::long_only("--ff-only", "Fast-forward only"),
            FlagSpec::long_only("--squash", "Squash commits into staging area"),
            FlagSpec::long_only("--abort", "Abort current conflict resolution"),
            FlagSpec::long_only("--continue", "Continue merge after resolving conflicts"),
        ],
    ),
    SubcommandSpec::simple(
        "rebase",
        "Reapply commits on top of another base tip",
        &[
            FlagSpec::new(
                Some("-i"),
                Some("--interactive"),
                None,
                "Interactively edit commit list",
            ),
            FlagSpec::long_only("--onto", "Replay commits onto specific target"),
            FlagSpec::long_only("--continue", "Continue after resolving conflicts"),
            FlagSpec::long_only("--abort", "Abort rebase and restore original branch"),
            FlagSpec::long_only("--skip", "Skip current conflicting commit"),
            FlagSpec::long_only("--autosquash", "Automatically squash fixup! commits"),
        ],
    ),
    SubcommandSpec::simple(
        "log",
        "Show commit logs",
        &[
            FlagSpec::long_only("--oneline", "Compact one line per commit"),
            FlagSpec::long_only("--graph", "Draw text-based commit graph"),
            FlagSpec::long_only("--all", "Show all refs"),
            FlagSpec::long_only("--decorate", "Print ref names"),
            FlagSpec::long_only("--stat", "Show diffstat for each commit"),
            FlagSpec::new(
                Some("-p"),
                Some("--patch"),
                None,
                "Show full patch per commit",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--max-count"),
                Some("<n>"),
                "Limit number of commits",
            ),
            FlagSpec::new(
                None,
                Some("--grep"),
                Some("<pattern>"),
                "Filter commits by message",
            ),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "diff",
        "Show changes between commits, working tree, and index",
        &[
            FlagSpec::long_only("--staged", "Show staged changes against HEAD"),
            FlagSpec::long_only("--cached", "Alias for --staged"),
            FlagSpec::long_only("--stat", "Show diffstat summary"),
            FlagSpec::long_only("--name-only", "Show only names of changed files"),
            FlagSpec::long_only("--name-status", "Show file names and change status"),
            FlagSpec::long_only("--word-diff", "Show inline word-level diff"),
        ],
    ),
    SubcommandSpec::with_nested(
        "stash",
        "Stash changes in a dirty working directory",
        &[FlagSpec::new(
            Some("-u"),
            Some("--include-untracked"),
            None,
            "Include untracked files",
        )],
        GIT_STASH_SUBCOMMANDS,
    ),
    SubcommandSpec::simple(
        "reset",
        "Reset current HEAD to a specified state",
        &[
            FlagSpec::long_only("--soft", "Move HEAD only; preserve index and working tree"),
            FlagSpec::long_only("--mixed", "Reset index; preserve working tree"),
            FlagSpec::long_only("--hard", "Reset index and discard working tree changes"),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "restore",
        "Restore working tree or staged files",
        &[
            FlagSpec::new(
                Some("-S"),
                Some("--staged"),
                None,
                "Unstage changes from index",
            ),
            FlagSpec::new(Some("-W"), Some("--worktree"), None, "Restore working tree"),
            FlagSpec::new(
                Some("-s"),
                Some("--source"),
                Some("<tree>"),
                "Restore from tree/commit",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "cherry-pick",
        "Apply changes introduced by existing commits",
        &[
            FlagSpec::long_only("--continue", "Continue cherry-pick sequence"),
            FlagSpec::long_only("--abort", "Cancel cherry-pick"),
            FlagSpec::new(
                Some("-n"),
                Some("--no-commit"),
                None,
                "Apply changes without committing",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "tag",
        "Create, list, delete, or verify tags",
        &[
            FlagSpec::new(
                Some("-a"),
                Some("--annotate"),
                Some("<tag>"),
                "Create an annotated tag",
            ),
            FlagSpec::new(
                Some("-m"),
                Some("--message"),
                Some("<msg>"),
                "Tag annotation message",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--delete"),
                Some("<tag>"),
                "Delete existing tag",
            ),
            FlagSpec::new(
                Some("-l"),
                Some("--list"),
                None,
                "List tags matching pattern",
            ),
        ],
    ),
    SubcommandSpec::with_nested(
        "remote",
        "Manage tracked remote repositories",
        &[FlagSpec::new(
            Some("-v"),
            Some("--verbose"),
            None,
            "Show remote URLs",
        )],
        GIT_REMOTE_SUBCOMMANDS,
    ),
    SubcommandSpec::simple(
        "clone",
        "Clone a repository into a new directory",
        &[
            FlagSpec::new(None, Some("--depth"), Some("<n>"), "Create shallow clone"),
            FlagSpec::new(
                Some("-b"),
                Some("--branch"),
                Some("<branch>"),
                "Checkout specific branch",
            ),
            FlagSpec::long_only("--recurse-submodules", "Initialize and clone submodules"),
        ],
    ),
    SubcommandSpec::simple(
        "init",
        "Create an empty Git repository",
        &[FlagSpec::new(
            Some("-b"),
            Some("--initial-branch"),
            Some("<name>"),
            "Initial branch name",
        )],
    ),
    SubcommandSpec::with_nested(
        "worktree",
        "Manage multiple working trees attached to the same repository",
        &[],
        GIT_WORKTREE_SUBCOMMANDS,
    ),
    SubcommandSpec::simple(
        "clean",
        "Remove untracked files from working tree",
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Force delete untracked files",
            ),
            FlagSpec::new(Some("-d"), None, None, "Remove untracked directories too"),
            FlagSpec::new(
                Some("-n"),
                Some("--dry-run"),
                None,
                "Show what would be removed",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "show",
        "Show commit, tag, or blob objects",
        &[
            FlagSpec::long_only("--stat", "Show diffstat summary"),
            FlagSpec::long_only("--name-only", "Show only modified file names"),
        ],
    ),
];

// ---------------------------------------------------------------------------
// Docker
// ---------------------------------------------------------------------------

const DOCKER_COMPOSE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "up",
        "Create and start compose services",
        &[
            FlagSpec::new(
                Some("-d"),
                Some("--detach"),
                None,
                "Run containers in background",
            ),
            FlagSpec::long_only("--build", "Rebuild images before starting"),
            FlagSpec::long_only("--force-recreate", "Recreate containers even if unchanged"),
            FlagSpec::long_only("--remove-orphans", "Remove undefined service containers"),
        ],
    ),
    SubcommandSpec::simple(
        "down",
        "Stop and remove compose containers and networks",
        &[
            FlagSpec::new(
                Some("-v"),
                Some("--volumes"),
                None,
                "Remove named and anonymous volumes",
            ),
            FlagSpec::long_only("--remove-orphans", "Remove orphan containers"),
        ],
    ),
    SubcommandSpec::simple(
        "logs",
        "View output from compose containers",
        &[
            FlagSpec::new(Some("-f"), Some("--follow"), None, "Follow log output"),
            FlagSpec::new(
                None,
                Some("--tail"),
                Some("<n>"),
                "Number of lines from end",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "ps",
        "List compose containers",
        &[FlagSpec::new(
            Some("-a"),
            Some("--all"),
            None,
            "Show stopped containers",
        )],
    ),
    SubcommandSpec::simple(
        "build",
        "Build or rebuild services",
        &[
            FlagSpec::long_only("--no-cache", "Do not use build cache"),
            FlagSpec::long_only("--pull", "Always pull newer base images"),
        ],
    ),
    SubcommandSpec::simple(
        "exec",
        "Execute a command in a running service container",
        &[
            FlagSpec::new(Some("-T"), None, None, "Disable pseudo-TTY allocation"),
            FlagSpec::new(
                Some("-u"),
                Some("--user"),
                Some("<user>"),
                "Run as specified user",
            ),
        ],
    ),
    SubcommandSpec::simple("restart", "Restart service containers", &[]),
];

const DOCKER_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "ps",
        "List containers",
        &[
            FlagSpec::new(
                Some("-a"),
                Some("--all"),
                None,
                "Show all containers (default shows running)",
            ),
            FlagSpec::new(
                Some("-q"),
                Some("--quiet"),
                None,
                "Only display container IDs",
            ),
            FlagSpec::new(
                None,
                Some("--format"),
                Some("<fmt>"),
                "Format output using Go template",
            ),
            FlagSpec::new(Some("-f"), Some("--filter"), Some("<k=v>"), "Filter output"),
        ],
    ),
    SubcommandSpec::simple(
        "run",
        "Create and run a new container from an image",
        &[
            FlagSpec::new(
                Some("-it"),
                None,
                None,
                "Interactive session with pseudo-TTY",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--detach"),
                None,
                "Run container in background",
            ),
            FlagSpec::long_only("--rm", "Automatically remove container when it exits"),
            FlagSpec::new(
                Some("-p"),
                Some("--publish"),
                Some("<host:cont>"),
                "Publish port(s) to host",
            ),
            FlagSpec::new(
                Some("-v"),
                Some("--volume"),
                Some("<src:dst>"),
                "Bind mount a volume",
            ),
            FlagSpec::new(
                Some("-e"),
                Some("--env"),
                Some("<K=V>"),
                "Set environment variables",
            ),
            FlagSpec::new(
                None,
                Some("--name"),
                Some("<name>"),
                "Assign a name to the container",
            ),
            FlagSpec::new(
                None,
                Some("--network"),
                Some("<net>"),
                "Connect container to network",
            ),
            FlagSpec::new(
                None,
                Some("--entrypoint"),
                Some("<cmd>"),
                "Override default ENTRYPOINT",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "exec",
        "Execute a command in a running container",
        &[
            FlagSpec::new(Some("-it"), None, None, "Interactive shell with pseudo-TTY"),
            FlagSpec::new(
                Some("-d"),
                Some("--detach"),
                None,
                "Run command in background",
            ),
            FlagSpec::new(
                Some("-u"),
                Some("--user"),
                Some("<user>"),
                "Username or UID",
            ),
            FlagSpec::new(
                Some("-w"),
                Some("--workdir"),
                Some("<dir>"),
                "Working directory inside container",
            ),
            FlagSpec::new(
                Some("-e"),
                Some("--env"),
                Some("<K=V>"),
                "Set environment variables",
            ),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "build",
        "Build an image from a Dockerfile",
        &[
            FlagSpec::new(
                Some("-t"),
                Some("--tag"),
                Some("<name:tag>"),
                "Name and tag the image",
            ),
            FlagSpec::new(
                Some("-f"),
                Some("--file"),
                Some("<Dockerfile>"),
                "Path to Dockerfile",
            ),
            FlagSpec::long_only("--no-cache", "Do not use build cache"),
            FlagSpec::new(
                None,
                Some("--build-arg"),
                Some("<K=V>"),
                "Set build-time variable",
            ),
            FlagSpec::new(
                None,
                Some("--platform"),
                Some("<os/arch>"),
                "Target platform",
            ),
            FlagSpec::new(
                None,
                Some("--target"),
                Some("<stage>"),
                "Target build stage",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "images",
        "List local images",
        &[
            FlagSpec::new(
                Some("-a"),
                Some("--all"),
                None,
                "Show all images including intermediate",
            ),
            FlagSpec::new(Some("-q"), Some("--quiet"), None, "Only show image IDs"),
        ],
    ),
    SubcommandSpec::simple(
        "logs",
        "Fetch the logs of a container",
        &[
            FlagSpec::new(Some("-f"), Some("--follow"), None, "Follow log output"),
            FlagSpec::new(
                Some("-n"),
                Some("--tail"),
                Some("<n>"),
                "Number of lines from the end",
            ),
            FlagSpec::new(Some("-t"), Some("--timestamps"), None, "Show timestamps"),
            FlagSpec::new(
                None,
                Some("--since"),
                Some("<time>"),
                "Show logs since timestamp/duration",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "pull",
        "Download an image from a registry",
        &[FlagSpec::new(
            None,
            Some("--platform"),
            Some("<os/arch>"),
            "Target platform",
        )],
    ),
    SubcommandSpec::simple("push", "Upload an image to a registry", &[]),
    SubcommandSpec::simple(
        "stop",
        "Stop one or more running containers",
        &[FlagSpec::new(
            Some("-t"),
            Some("--time"),
            Some("<sec>"),
            "Seconds to wait before killing",
        )],
    ),
    SubcommandSpec::simple("start", "Start one or more stopped containers", &[]),
    SubcommandSpec::simple("restart", "Restart one or more containers", &[]),
    SubcommandSpec::simple(
        "rm",
        "Remove one or more containers",
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Force removal of running container",
            ),
            FlagSpec::new(
                Some("-v"),
                Some("--volumes"),
                None,
                "Remove anonymous volumes",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "rmi",
        "Remove one or more images",
        &[FlagSpec::new(
            Some("-f"),
            Some("--force"),
            None,
            "Force removal",
        )],
    ),
    SubcommandSpec::with_nested(
        "compose",
        "Define and run multi-container applications",
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--file"),
                Some("<yaml>"),
                "Compose configuration file",
            ),
            FlagSpec::new(
                Some("-p"),
                Some("--project-name"),
                Some("<name>"),
                "Project name",
            ),
        ],
        DOCKER_COMPOSE_SUBCOMMANDS,
    ),
    SubcommandSpec::simple(
        "inspect",
        "Return low-level JSON on Docker objects",
        &[FlagSpec::new(
            Some("-f"),
            Some("--format"),
            Some("<fmt>"),
            "Go template format",
        )],
    ),
    SubcommandSpec::simple(
        "stats",
        "Display live container resource usage stream",
        &[FlagSpec::long_only(
            "--no-stream",
            "Disable streaming and pull first result",
        )],
    ),
    SubcommandSpec::simple_with_path(
        "cp",
        "Copy files/folders between a container and the local filesystem",
        &[],
    ),
    SubcommandSpec::simple("network", "Manage Docker networks", &[]),
    SubcommandSpec::simple("volume", "Manage Docker volumes", &[]),
    SubcommandSpec::simple("system", "Manage Docker system & disk usage", &[]),
];

// ---------------------------------------------------------------------------
// Kubectl
// ---------------------------------------------------------------------------

const KUBECTL_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "get",
        "Display one or many Kubernetes resources",
        &[
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                Some("-A"),
                Some("--all-namespaces"),
                None,
                "List across all namespaces",
            ),
            FlagSpec::new(
                Some("-o"),
                Some("--output"),
                Some("<wide|yaml|json>"),
                "Output format",
            ),
            FlagSpec::new(Some("-w"), Some("--watch"), None, "Watch for live changes"),
            FlagSpec::new(
                Some("-l"),
                Some("--selector"),
                Some("<k=v>"),
                "Label selector filter",
            ),
            FlagSpec::long_only("--show-labels", "Show all labels as last column"),
        ],
    ),
    SubcommandSpec::simple(
        "describe",
        "Show details of a specific resource or group",
        &[
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                Some("-l"),
                Some("--selector"),
                Some("<k=v>"),
                "Label selector",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "logs",
        "Print logs for a container in a pod",
        &[
            FlagSpec::new(Some("-f"), Some("--follow"), None, "Stream logs live"),
            FlagSpec::new(
                Some("-c"),
                Some("--container"),
                Some("<name>"),
                "Target container name",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                Some("-p"),
                Some("--previous"),
                None,
                "Logs from previous terminated container",
            ),
            FlagSpec::new(
                None,
                Some("--tail"),
                Some("<n>"),
                "Lines of recent logs to display",
            ),
            FlagSpec::new(
                None,
                Some("--since"),
                Some("<dur>"),
                "Logs newer than duration (e.g. 5m)",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "exec",
        "Execute a command in a container",
        &[
            FlagSpec::new(Some("-it"), None, None, "Interactive shell with TTY"),
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                Some("-c"),
                Some("--container"),
                Some("<name>"),
                "Target container name",
            ),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "apply",
        "Apply configuration to a resource from file or stdin",
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--filename"),
                Some("<path>"),
                "Manifest file or directory",
            ),
            FlagSpec::new(
                Some("-k"),
                Some("--kustomize"),
                Some("<dir>"),
                "Kustomize directory",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                None,
                Some("--dry-run"),
                Some("<client|server>"),
                "Preview changes without persisting",
            ),
        ],
    ),
    SubcommandSpec::simple_with_path(
        "delete",
        "Delete resources by file, name, or selector",
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--filename"),
                Some("<path>"),
                "Manifest file",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::long_only("--force", "Immediate deletion"),
            FlagSpec::new(
                None,
                Some("--grace-period"),
                Some("<sec>"),
                "Grace period in seconds",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "port-forward",
        "Forward one or more local ports to a pod",
        &[
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                None,
                Some("--address"),
                Some("<ip>"),
                "Local bind addresses",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "rollout",
        "Manage deployment/daemonset rollouts",
        &[FlagSpec::new(
            Some("-n"),
            Some("--namespace"),
            Some("<ns>"),
            "Target namespace",
        )],
    ),
    SubcommandSpec::simple(
        "scale",
        "Set a new size for a deployment or statefulset",
        &[
            FlagSpec::new(
                None,
                Some("--replicas"),
                Some("<n>"),
                "Desired replica count",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "top",
        "Display CPU/memory resource usage for nodes or pods",
        &[
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(Some("-A"), Some("--all-namespaces"), None, "All namespaces"),
            FlagSpec::long_only("--containers", "Show per-container metrics"),
        ],
    ),
    SubcommandSpec::simple("config", "Modify kubeconfig contexts and clusters", &[]),
    SubcommandSpec::simple(
        "edit",
        "Edit a resource on the server",
        &[FlagSpec::new(
            Some("-n"),
            Some("--namespace"),
            Some("<ns>"),
            "Target namespace",
        )],
    ),
    SubcommandSpec::simple(
        "events",
        "List cluster events",
        &[
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(Some("-w"), Some("--watch"), None, "Watch events"),
        ],
    ),
    SubcommandSpec::simple(
        "cp",
        "Copy files and directories to and from containers",
        &[],
    ),
];

// ---------------------------------------------------------------------------
// Cargo
// ---------------------------------------------------------------------------

const CARGO_COMMON_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-p"),
        Some("--package"),
        Some("<spec>"),
        "Package to target",
    ),
    FlagSpec::long_only("--workspace", "Target all workspace members"),
    FlagSpec::long_only("--release", "Build with release optimizations"),
    FlagSpec::long_only(
        "--all-targets",
        "Check/build/test lib, bins, tests, benches, examples",
    ),
    FlagSpec::long_only("--all-features", "Activate all available features"),
    FlagSpec::long_only("--no-default-features", "Do not activate default features"),
    FlagSpec::new(
        Some("-F"),
        Some("--features"),
        Some("<list>"),
        "Comma-separated features",
    ),
    FlagSpec::new(
        Some("-j"),
        Some("--jobs"),
        Some("<n>"),
        "Number of parallel jobs",
    ),
    FlagSpec::long_only("--offline", "Run without accessing the network"),
];

const CARGO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "build",
        "Compile the current package or workspace",
        CARGO_COMMON_FLAGS,
    ),
    SubcommandSpec::simple(
        "check",
        "Analyze packages and report errors without codegen",
        CARGO_COMMON_FLAGS,
    ),
    SubcommandSpec::simple(
        "run",
        "Run a binary or example of the local package",
        &[
            FlagSpec::new(
                Some("-p"),
                Some("--package"),
                Some("<spec>"),
                "Package with target binary",
            ),
            FlagSpec::new(None, Some("--bin"), Some("<name>"), "Name of binary target"),
            FlagSpec::new(
                None,
                Some("--example"),
                Some("<name>"),
                "Name of example target",
            ),
            FlagSpec::long_only("--release", "Run in release mode"),
            FlagSpec::long_only("--no-default-features", "Disable default features"),
            FlagSpec::new(
                Some("-F"),
                Some("--features"),
                Some("<list>"),
                "Features to activate",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "test",
        "Run unit and integration tests",
        &[
            FlagSpec::new(
                Some("-p"),
                Some("--package"),
                Some("<spec>"),
                "Package to test",
            ),
            FlagSpec::long_only("--workspace", "Test all workspace members"),
            FlagSpec::long_only("--lib", "Test only this package's library"),
            FlagSpec::long_only("--benches", "Compile and test benchmark targets"),
            FlagSpec::long_only("--doc", "Test only documentation tests"),
            FlagSpec::long_only("--no-run", "Compile tests without running them"),
            FlagSpec::long_only("--release", "Test in release mode"),
            FlagSpec::long_only("--all-targets", "Test all targets"),
        ],
    ),
    SubcommandSpec::simple(
        "clippy",
        "Catch common mistakes and improve Rust code",
        &[
            FlagSpec::new(
                Some("-p"),
                Some("--package"),
                Some("<spec>"),
                "Package to lint",
            ),
            FlagSpec::long_only("--workspace", "Lint all workspace members"),
            FlagSpec::long_only("--all-targets", "Lint all targets"),
            FlagSpec::long_only("--all-features", "Enable all features"),
            FlagSpec::long_only("--fix", "Automatically apply Clippy suggestions"),
        ],
    ),
    SubcommandSpec::simple(
        "bench",
        "Execute Criterion or libtest benchmarks",
        &[
            FlagSpec::new(
                Some("-p"),
                Some("--package"),
                Some("<spec>"),
                "Package to benchmark",
            ),
            FlagSpec::new(
                None,
                Some("--bench"),
                Some("<name>"),
                "Specific bench target",
            ),
            FlagSpec::long_only("--no-run", "Compile benchmarks without running"),
        ],
    ),
    SubcommandSpec::simple(
        "fmt",
        "Format Rust source files with rustfmt",
        &[
            FlagSpec::long_only("--check", "Fail if formatting diffs exist"),
            FlagSpec::long_only("--all", "Format all workspace packages"),
        ],
    ),
    SubcommandSpec::simple(
        "doc",
        "Build package documentation",
        &[
            FlagSpec::long_only("--open", "Open docs in browser"),
            FlagSpec::long_only("--no-deps", "Don't build docs for dependencies"),
        ],
    ),
    SubcommandSpec::simple(
        "add",
        "Add dependencies to Cargo.toml",
        &[
            FlagSpec::long_only("--dev", "Add as dev-dependency"),
            FlagSpec::new(
                Some("-F"),
                Some("--features"),
                Some("<list>"),
                "Features to enable",
            ),
            FlagSpec::long_only("--no-default-features", "Disable default features"),
        ],
    ),
    SubcommandSpec::simple("remove", "Remove dependencies from Cargo.toml", &[]),
    SubcommandSpec::simple("update", "Update dependencies in Cargo.lock", &[]),
    SubcommandSpec::simple("clean", "Remove target build artifacts", &[]),
    SubcommandSpec::simple(
        "tree",
        "Display dependency graph",
        &[
            FlagSpec::new(
                Some("-d"),
                Some("--duplicates"),
                None,
                "Show duplicate dependency versions",
            ),
            FlagSpec::new(
                Some("-i"),
                Some("--invert"),
                Some("<pkg>"),
                "Invert tree to show dependents",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "metadata",
        "Output workspace metadata as JSON",
        &[
            FlagSpec::long_only("--format-version", "Format version (1)"),
            FlagSpec::long_only("--no-deps", "Exclude dependency info"),
        ],
    ),
    SubcommandSpec::simple(
        "new",
        "Create a new Cargo package",
        &[
            FlagSpec::long_only("--lib", "Use a library template"),
            FlagSpec::long_only("--bin", "Use a binary template"),
        ],
    ),
    SubcommandSpec::simple(
        "install",
        "Install a Rust binary crate",
        &[
            FlagSpec::long_only("--locked", "Use Cargo.lock from crate"),
            FlagSpec::long_only("--path", "Install from local path"),
        ],
    ),
    SubcommandSpec::simple(
        "publish",
        "Upload package to crates.io",
        &[FlagSpec::long_only(
            "--dry-run",
            "Perform checks without uploading",
        )],
    ),
];

// ---------------------------------------------------------------------------
// npm / pnpm
// ---------------------------------------------------------------------------

const NPM_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "install",
        "Install package dependencies",
        &[
            FlagSpec::new(
                Some("-D"),
                Some("--save-dev"),
                None,
                "Save to devDependencies",
            ),
            FlagSpec::new(Some("-g"), Some("--global"), None, "Install globally"),
            FlagSpec::long_only("--legacy-peer-deps", "Ignore peer dependency conflicts"),
        ],
    ),
    SubcommandSpec::simple("ci", "Clean install directly from package-lock.json", &[]),
    SubcommandSpec::simple("run", "Run a script defined in package.json", &[]),
    SubcommandSpec::simple("test", "Run project test suite", &[]),
    SubcommandSpec::simple("start", "Run the start script", &[]),
    SubcommandSpec::simple("uninstall", "Remove a dependency", &[]),
    SubcommandSpec::simple("update", "Update packages", &[]),
    SubcommandSpec::simple(
        "audit",
        "Run security vulnerability audit",
        &[FlagSpec::long_only(
            "--fix",
            "Automatically install compatible fixes",
        )],
    ),
    SubcommandSpec::simple("outdated", "Check for outdated packages", &[]),
    SubcommandSpec::simple(
        "init",
        "Create a package.json file",
        &[FlagSpec::new(
            Some("-y"),
            Some("--yes"),
            None,
            "Accept all defaults",
        )],
    ),
    SubcommandSpec::simple(
        "exec",
        "Run a command from local or remote npm package",
        &[],
    ),
    SubcommandSpec::simple(
        "publish",
        "Publish package to registry",
        &[FlagSpec::new(
            None,
            Some("--access"),
            Some("<public|restricted>"),
            "Package visibility",
        )],
    ),
];

const PNPM_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "install",
        "Install all dependencies for a project",
        &[
            FlagSpec::long_only("--frozen-lockfile", "Fail if lockfile needs updates"),
            FlagSpec::long_only("--offline", "Use only local store"),
        ],
    ),
    SubcommandSpec::simple(
        "add",
        "Install a package and add to package.json",
        &[
            FlagSpec::new(
                Some("-D"),
                Some("--save-dev"),
                None,
                "Save to devDependencies",
            ),
            FlagSpec::new(
                Some("-w"),
                Some("--workspace-root"),
                None,
                "Add to workspace root",
            ),
            FlagSpec::new(
                Some("-F"),
                Some("--filter"),
                Some("<pkg>"),
                "Target workspace package",
            ),
        ],
    ),
    SubcommandSpec::simple("remove", "Remove a package", &[]),
    SubcommandSpec::simple(
        "run",
        "Run a package.json script",
        &[
            FlagSpec::new(
                Some("-r"),
                Some("--recursive"),
                None,
                "Run in all workspace packages",
            ),
            FlagSpec::new(
                Some("-F"),
                Some("--filter"),
                Some("<pkg>"),
                "Filter workspace packages",
            ),
        ],
    ),
    SubcommandSpec::simple("test", "Run test script", &[]),
    SubcommandSpec::simple("build", "Run build script", &[]),
    SubcommandSpec::simple(
        "dlx",
        "Fetch and run a package binary without installing",
        &[],
    ),
    SubcommandSpec::simple(
        "update",
        "Update packages to latest matching version",
        &[
            FlagSpec::new(
                Some("-i"),
                Some("--interactive"),
                None,
                "Interactively pick updates",
            ),
            FlagSpec::long_only("--latest", "Ignore semver ranges"),
        ],
    ),
    SubcommandSpec::simple("why", "Show packages depending on a given package", &[]),
    SubcommandSpec::simple("store", "Manage pnpm content-addressable store", &[]),
];

// ---------------------------------------------------------------------------
// SSH / SCP / SFTP
// ---------------------------------------------------------------------------

const SSH_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-i"),
        None,
        Some("<identity_file>"),
        "Private key file for public-key auth",
    ),
    FlagSpec::new(Some("-p"), None, Some("<port>"), "Remote SSH port"),
    FlagSpec::new(
        Some("-L"),
        None,
        Some("<[bind:]port:host:hostport>"),
        "Local port forwarding",
    ),
    FlagSpec::new(
        Some("-R"),
        None,
        Some("<[bind:]port:host:hostport>"),
        "Remote port forwarding",
    ),
    FlagSpec::new(
        Some("-D"),
        None,
        Some("<[bind:]port>"),
        "Dynamic SOCKS5 proxy forwarding",
    ),
    FlagSpec::new(
        Some("-J"),
        None,
        Some("<destination>"),
        "Jump host(s) (ProxyJump)",
    ),
    FlagSpec::new(
        Some("-F"),
        None,
        Some("<configfile>"),
        "Alternative per-user ssh_config",
    ),
    FlagSpec::new(
        Some("-o"),
        None,
        Some("<Option=Val>"),
        "Pass ssh_config option",
    ),
    FlagSpec::new(
        Some("-N"),
        None,
        None,
        "Do not execute remote command (tunnels only)",
    ),
    FlagSpec::new(
        Some("-f"),
        None,
        None,
        "Go to background before command execution",
    ),
    FlagSpec::new(
        Some("-A"),
        None,
        None,
        "Enable SSH authentication agent forwarding",
    ),
    FlagSpec::new(Some("-t"), None, None, "Force pseudo-terminal allocation"),
    FlagSpec::new(Some("-T"), None, None, "Disable pseudo-terminal allocation"),
    FlagSpec::new(Some("-v"), None, None, "Verbose debug output"),
    FlagSpec::new(Some("-C"), None, None, "Enable compression"),
    FlagSpec::new(Some("-q"), None, None, "Quiet mode (suppress warnings)"),
    FlagSpec::new(Some("-4"), None, None, "Force IPv4 addresses only"),
    FlagSpec::new(Some("-6"), None, None, "Force IPv6 addresses only"),
    FlagSpec::new(Some("-X"), None, None, "Enable X11 forwarding"),
    FlagSpec::new(
        Some("-W"),
        None,
        Some("<host:port>"),
        "Forward stdio to host:port",
    ),
];

const SCP_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-r"),
        None,
        None,
        "Recursively copy entire directories",
    ),
    FlagSpec::new(Some("-P"), None, Some("<port>"), "Remote SSH port"),
    FlagSpec::new(
        Some("-i"),
        None,
        Some("<identity_file>"),
        "Private key file",
    ),
    FlagSpec::new(Some("-J"), None, Some("<jump>"), "Jump host (ProxyJump)"),
    FlagSpec::new(Some("-C"), None, None, "Enable compression"),
    FlagSpec::new(
        Some("-p"),
        None,
        None,
        "Preserve modification times and modes",
    ),
    FlagSpec::new(
        Some("-q"),
        None,
        None,
        "Quiet mode (disable progress meter)",
    ),
    FlagSpec::new(Some("-v"), None, None, "Verbose mode"),
    FlagSpec::new(Some("-o"), None, Some("<Option=Val>"), "Pass SSH option"),
    FlagSpec::new(Some("-l"), None, Some("<kbit/s>"), "Limit bandwidth usage"),
    FlagSpec::new(
        Some("-O"),
        None,
        None,
        "Use legacy SCP protocol instead of SFTP",
    ),
];

const SFTP_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(Some("-P"), None, Some("<port>"), "Remote SSH port"),
    FlagSpec::new(
        Some("-i"),
        None,
        Some("<identity_file>"),
        "Private key file",
    ),
    FlagSpec::new(
        Some("-b"),
        None,
        Some("<batchfile>"),
        "Read commands from batch file",
    ),
    FlagSpec::new(Some("-J"), None, Some("<jump>"), "Jump host (ProxyJump)"),
    FlagSpec::new(Some("-r"), None, None, "Recursively copy directories"),
    FlagSpec::new(Some("-C"), None, None, "Enable compression"),
    FlagSpec::new(Some("-o"), None, Some("<Option=Val>"), "Pass SSH option"),
    FlagSpec::new(Some("-v"), None, None, "Verbose debug output"),
];

// ---------------------------------------------------------------------------
// Systemctl / Go / Rustup / Tmux
// ---------------------------------------------------------------------------

const SYSTEMCTL_FLAGS: &[FlagSpec] = &[
    FlagSpec::long_only("--user", "Talk to the calling user's service manager"),
    FlagSpec::long_only(
        "--now",
        "Start/stop unit immediately when enabling/disabling",
    ),
    FlagSpec::long_only("--no-pager", "Do not pipe output into a pager"),
    FlagSpec::new(
        Some("-l"),
        Some("--full"),
        None,
        "Do not ellipsize unit names or output",
    ),
    FlagSpec::new(
        Some("-t"),
        Some("--type"),
        Some("<type>"),
        "Filter unit type (service, timer, socket)",
    ),
    FlagSpec::long_only("--failed", "Show failed units only"),
];

const SYSTEMCTL_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "status",
        "Show runtime status of one or more units",
        SYSTEMCTL_FLAGS,
    ),
    SubcommandSpec::simple("start", "Start one or more units", &[]),
    SubcommandSpec::simple("stop", "Stop one or more units", &[]),
    SubcommandSpec::simple("restart", "Restart one or more units", &[]),
    SubcommandSpec::simple("reload", "Reload unit configuration without restart", &[]),
    SubcommandSpec::simple(
        "enable",
        "Enable unit(s) to start at boot",
        &[FlagSpec::long_only("--now", "Also start unit immediately")],
    ),
    SubcommandSpec::simple(
        "disable",
        "Disable unit(s) from starting at boot",
        &[FlagSpec::long_only("--now", "Also stop unit immediately")],
    ),
    SubcommandSpec::simple("is-active", "Check whether units are active", &[]),
    SubcommandSpec::simple("is-enabled", "Check whether unit files are enabled", &[]),
    SubcommandSpec::simple("daemon-reload", "Reload systemd manager configuration", &[]),
    SubcommandSpec::simple(
        "list-units",
        "List units currently in memory",
        SYSTEMCTL_FLAGS,
    ),
    SubcommandSpec::simple("list-unit-files", "List installed unit files", &[]),
    SubcommandSpec::simple("cat", "Show unit files and drop-in overrides", &[]),
    SubcommandSpec::simple(
        "edit",
        "Edit unit drop-in snippet",
        &[FlagSpec::long_only(
            "--full",
            "Edit a complete copy of the unit file",
        )],
    ),
];

const GO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("run", "Compile and run Go program", &[]),
    SubcommandSpec::simple(
        "build",
        "Compile packages and dependencies",
        &[
            FlagSpec::new(Some("-o"), None, Some("<output>"), "Output binary path"),
            FlagSpec::long_only("-race", "Enable data race detector"),
            FlagSpec::new(None, Some("-ldflags"), Some("<flags>"), "Linker flags"),
        ],
    ),
    SubcommandSpec::simple(
        "test",
        "Test Go packages",
        &[
            FlagSpec::new(Some("-v"), None, None, "Verbose test output"),
            FlagSpec::new(
                None,
                Some("-run"),
                Some("<regex>"),
                "Run only matching tests",
            ),
            FlagSpec::new(
                None,
                Some("-bench"),
                Some("<regex>"),
                "Run matching benchmarks",
            ),
            FlagSpec::long_only("-race", "Enable data race detector"),
            FlagSpec::long_only("-cover", "Enable coverage analysis"),
            FlagSpec::new(None, Some("-count"), Some("<n>"), "Run each test n times"),
        ],
    ),
    SubcommandSpec::simple(
        "mod",
        "Module maintenance (tidy, download, init, vendor)",
        &[],
    ),
    SubcommandSpec::simple("get", "Add or update module dependencies", &[]),
    SubcommandSpec::simple("fmt", "Format Go source files", &[]),
    SubcommandSpec::simple("vet", "Report likely mistakes in Go packages", &[]),
    SubcommandSpec::simple("install", "Compile and install Go binary", &[]),
    SubcommandSpec::simple("generate", "Generate Go files by processing source", &[]),
    SubcommandSpec::simple("env", "Print Go environment information", &[]),
    SubcommandSpec::simple("version", "Print Go version", &[]),
];

const RUSTUP_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("update", "Update Rust toolchains and rustup", &[]),
    SubcommandSpec::simple("show", "Show active and installed toolchains", &[]),
    SubcommandSpec::simple("default", "Set default toolchain", &[]),
    SubcommandSpec::simple("toolchain", "Modify or query installed toolchains", &[]),
    SubcommandSpec::simple("target", "Modify a toolchain's supported targets", &[]),
    SubcommandSpec::simple(
        "component",
        "Modify a toolchain's installed components",
        &[],
    ),
    SubcommandSpec::simple("override", "Modify directory toolchain overrides", &[]),
    SubcommandSpec::simple("run", "Run a command with a specific toolchain", &[]),
    SubcommandSpec::simple("which", "Display binary path run for a given command", &[]),
    SubcommandSpec::simple("doc", "Open Rust documentation in browser", &[]),
];

const TMUX_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "new-session",
        "Create a new tmux session",
        &[
            FlagSpec::new(Some("-s"), None, Some("<name>"), "Session name"),
            FlagSpec::new(Some("-d"), None, None, "Start detached"),
            FlagSpec::new(Some("-A"), None, None, "Attach if session already exists"),
        ],
    ),
    SubcommandSpec::simple(
        "attach-session",
        "Attach to an existing session",
        &[
            FlagSpec::new(Some("-t"), None, Some("<target>"), "Target session name"),
            FlagSpec::new(Some("-d"), None, None, "Detach other clients"),
        ],
    ),
    SubcommandSpec::simple("ls", "List active sessions", &[]),
    SubcommandSpec::simple(
        "kill-session",
        "Destroy a specific session",
        &[FlagSpec::new(
            Some("-t"),
            None,
            Some("<target>"),
            "Target session name",
        )],
    ),
    SubcommandSpec::simple("kill-server", "Kill the tmux server and all sessions", &[]),
    SubcommandSpec::simple("detach-client", "Detach the current client", &[]),
    SubcommandSpec::simple("rename-session", "Rename a session", &[]),
    SubcommandSpec::simple("source-file", "Reload tmux configuration file", &[]),
];

// ---------------------------------------------------------------------------
// Core Unix / DevOps Utilities
// ---------------------------------------------------------------------------

const TAR_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(Some("-c"), Some("--create"), None, "Create a new archive"),
    FlagSpec::new(
        Some("-x"),
        Some("--extract"),
        None,
        "Extract files from an archive",
    ),
    FlagSpec::new(
        Some("-t"),
        Some("--list"),
        None,
        "List contents of an archive",
    ),
    FlagSpec::new(
        Some("-z"),
        Some("--gzip"),
        None,
        "Filter archive through gzip",
    ),
    FlagSpec::new(
        Some("-j"),
        Some("--bzip2"),
        None,
        "Filter archive through bzip2",
    ),
    FlagSpec::new(Some("-J"), Some("--xz"), None, "Filter archive through xz"),
    FlagSpec::long_only("--zstd", "Filter archive through zstd"),
    FlagSpec::new(
        Some("-v"),
        Some("--verbose"),
        None,
        "Verbosely list files processed",
    ),
    FlagSpec::new(
        Some("-f"),
        Some("--file"),
        Some("<archive>"),
        "Archive file path",
    ),
    FlagSpec::new(
        Some("-C"),
        Some("--directory"),
        Some("<dir>"),
        "Change to directory before operating",
    ),
    FlagSpec::new(
        None,
        Some("--strip-components"),
        Some("<n>"),
        "Strip leading path components",
    ),
    FlagSpec::new(
        None,
        Some("--exclude"),
        Some("<pattern>"),
        "Exclude matching files",
    ),
];

const GREP_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-i"),
        Some("--ignore-case"),
        None,
        "Case-insensitive matching",
    ),
    FlagSpec::new(
        Some("-r"),
        Some("--recursive"),
        None,
        "Recursively search directories",
    ),
    FlagSpec::new(
        Some("-n"),
        Some("--line-number"),
        None,
        "Print line numbers",
    ),
    FlagSpec::new(
        Some("-l"),
        Some("--files-with-matches"),
        None,
        "Print only matching file names",
    ),
    FlagSpec::new(
        Some("-v"),
        Some("--invert-match"),
        None,
        "Select non-matching lines",
    ),
    FlagSpec::new(
        Some("-c"),
        Some("--count"),
        None,
        "Print count of matching lines",
    ),
    FlagSpec::new(
        Some("-E"),
        Some("--extended-regexp"),
        None,
        "Extended regular expressions",
    ),
    FlagSpec::new(
        Some("-F"),
        Some("--fixed-strings"),
        None,
        "Interpret pattern as literal string",
    ),
    FlagSpec::new(
        Some("-P"),
        Some("--perl-regexp"),
        None,
        "Perl-compatible regular expressions",
    ),
    FlagSpec::new(
        Some("-w"),
        Some("--word-regexp"),
        None,
        "Match whole words only",
    ),
    FlagSpec::new(
        Some("-o"),
        Some("--only-matching"),
        None,
        "Print only matched parts",
    ),
    FlagSpec::new(
        Some("-A"),
        Some("--after-context"),
        Some("<n>"),
        "Print n lines after match",
    ),
    FlagSpec::new(
        Some("-B"),
        Some("--before-context"),
        Some("<n>"),
        "Print n lines before match",
    ),
    FlagSpec::new(
        Some("-C"),
        Some("--context"),
        Some("<n>"),
        "Print n lines around match",
    ),
    FlagSpec::new(
        None,
        Some("--color"),
        Some("<auto|always|never>"),
        "Highlight matches",
    ),
];

const RG_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-i"),
        Some("--ignore-case"),
        None,
        "Case-insensitive search",
    ),
    FlagSpec::new(
        Some("-S"),
        Some("--smart-case"),
        None,
        "Smart case sensitivity",
    ),
    FlagSpec::new(
        Some("-F"),
        Some("--fixed-strings"),
        None,
        "Treat pattern as literal string",
    ),
    FlagSpec::new(
        Some("-w"),
        Some("--word-regexp"),
        None,
        "Match whole words only",
    ),
    FlagSpec::new(Some("-n"), Some("--line-number"), None, "Show line numbers"),
    FlagSpec::new(
        Some("-l"),
        Some("--files-with-matches"),
        None,
        "Print paths with matches",
    ),
    FlagSpec::new(
        Some("-c"),
        Some("--count"),
        None,
        "Show match count per file",
    ),
    FlagSpec::new(Some("-v"), Some("--invert-match"), None, "Invert matching"),
    FlagSpec::long_only("--hidden", "Search hidden files and directories"),
    FlagSpec::long_only("--no-ignore", "Don't respect .gitignore files"),
    FlagSpec::new(
        Some("-g"),
        Some("--glob"),
        Some("<glob>"),
        "Include/exclude files matching glob",
    ),
    FlagSpec::new(
        Some("-t"),
        Some("--type"),
        Some("<type>"),
        "Only search files matching type (e.g. rust)",
    ),
    FlagSpec::new(
        Some("-T"),
        Some("--type-not"),
        Some("<type>"),
        "Exclude files matching type",
    ),
    FlagSpec::new(
        Some("-A"),
        Some("--after-context"),
        Some("<n>"),
        "Lines after match",
    ),
    FlagSpec::new(
        Some("-B"),
        Some("--before-context"),
        Some("<n>"),
        "Lines before match",
    ),
    FlagSpec::new(
        Some("-C"),
        Some("--context"),
        Some("<n>"),
        "Lines before and after match",
    ),
    FlagSpec::long_only("--files", "List files that would be searched"),
    FlagSpec::long_only("--json", "Emit results as JSON lines"),
    FlagSpec::long_only("--stats", "Print search statistics"),
];

const FIND_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-name"),
        None,
        Some("<pattern>"),
        "Match filename (case-sensitive)",
    ),
    FlagSpec::new(
        Some("-iname"),
        None,
        Some("<pattern>"),
        "Match filename (case-insensitive)",
    ),
    FlagSpec::new(
        Some("-type"),
        None,
        Some("<f|d|l>"),
        "File type (file, directory, symlink)",
    ),
    FlagSpec::new(
        Some("-maxdepth"),
        None,
        Some("<n>"),
        "Descend at most n directory levels",
    ),
    FlagSpec::new(
        Some("-mindepth"),
        None,
        Some("<n>"),
        "Do not apply tests at levels < n",
    ),
    FlagSpec::new(Some("-size"), None, Some("<+10M>"), "Filter by file size"),
    FlagSpec::new(
        Some("-mtime"),
        None,
        Some("<-7>"),
        "Modified time in 24-hour periods",
    ),
    FlagSpec::new(
        Some("-mmin"),
        None,
        Some("<-60>"),
        "Modified time in minutes",
    ),
    FlagSpec::new(
        Some("-path"),
        None,
        Some("<pattern>"),
        "Match full path pattern",
    ),
    FlagSpec::new(
        Some("-exec"),
        None,
        Some("<cmd {} \\;>"),
        "Execute command on each match",
    ),
    FlagSpec::new(Some("-delete"), None, None, "Delete matched files"),
    FlagSpec::new(
        Some("-print0"),
        None,
        None,
        "Print null-terminated paths for xargs -0",
    ),
];

const LS_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(Some("-l"), None, None, "Use long listing format"),
    FlagSpec::new(Some("-a"), Some("--all"), None, "Include dotfiles"),
    FlagSpec::new(
        Some("-A"),
        Some("--almost-all"),
        None,
        "Include dotfiles except . and ..",
    ),
    FlagSpec::new(
        Some("-h"),
        Some("--human-readable"),
        None,
        "Human-readable sizes (K, M, G)",
    ),
    FlagSpec::new(
        Some("-t"),
        None,
        None,
        "Sort by modification time, newest first",
    ),
    FlagSpec::new(Some("-r"), Some("--reverse"), None, "Reverse sort order"),
    FlagSpec::new(Some("-S"), None, None, "Sort by file size, largest first"),
    FlagSpec::new(
        Some("-R"),
        Some("--recursive"),
        None,
        "List subdirectories recursively",
    ),
    FlagSpec::new(Some("-1"), None, None, "List one file per line"),
    FlagSpec::long_only(
        "--group-directories-first",
        "Group directories before files",
    ),
];

const CURL_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-X"),
        Some("--request"),
        Some("<METHOD>"),
        "HTTP request method (GET/POST/PUT/DELETE)",
    ),
    FlagSpec::new(
        Some("-H"),
        Some("--header"),
        Some("<Header: Val>"),
        "Pass custom HTTP header",
    ),
    FlagSpec::new(Some("-d"), Some("--data"), Some("<data>"), "HTTP POST data"),
    FlagSpec::new(
        None,
        Some("--data-raw"),
        Some("<data>"),
        "HTTP POST raw data",
    ),
    FlagSpec::new(
        None,
        Some("--json"),
        Some("<json>"),
        "Send JSON with Content-Type/Accept headers",
    ),
    FlagSpec::new(
        Some("-i"),
        Some("--include"),
        None,
        "Include response headers in output",
    ),
    FlagSpec::new(Some("-I"), Some("--head"), None, "Fetch HTTP headers only"),
    FlagSpec::new(
        Some("-L"),
        Some("--location"),
        None,
        "Follow HTTP redirects",
    ),
    FlagSpec::new(
        Some("-s"),
        Some("--silent"),
        None,
        "Silent mode (hide progress)",
    ),
    FlagSpec::new(
        Some("-S"),
        Some("--show-error"),
        None,
        "Show error even in silent mode",
    ),
    FlagSpec::new(
        Some("-v"),
        Some("--verbose"),
        None,
        "Verbose TLS/HTTP connection details",
    ),
    FlagSpec::new(
        Some("-o"),
        Some("--output"),
        Some("<file>"),
        "Write output to file",
    ),
    FlagSpec::new(
        Some("-O"),
        Some("--remote-name"),
        None,
        "Write output to file named like remote",
    ),
    FlagSpec::new(
        Some("-u"),
        Some("--user"),
        Some("<user:pass>"),
        "Server authentication credentials",
    ),
    FlagSpec::new(
        Some("-k"),
        Some("--insecure"),
        None,
        "Allow insecure TLS connections",
    ),
    FlagSpec::new(
        Some("-f"),
        Some("--fail"),
        None,
        "Fail silently on HTTP errors",
    ),
    FlagSpec::new(
        None,
        Some("--max-time"),
        Some("<sec>"),
        "Maximum transfer time",
    ),
    FlagSpec::new(
        None,
        Some("--retry"),
        Some("<n>"),
        "Retry transient failures",
    ),
    FlagSpec::new(
        Some("-x"),
        Some("--proxy"),
        Some("<url>"),
        "Use HTTP/SOCKS proxy",
    ),
    FlagSpec::long_only("--compressed", "Request compressed response"),
];

const PYTHON_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-m"),
        None,
        Some("<module>"),
        "Run library module as script (e.g. venv, http.server)",
    ),
    FlagSpec::new(
        Some("-c"),
        None,
        Some("<code>"),
        "Execute Python program string",
    ),
    FlagSpec::new(Some("-u"), None, None, "Force unbuffered stdout and stderr"),
    FlagSpec::new(
        Some("-i"),
        None,
        None,
        "Inspect interactively after running script",
    ),
    FlagSpec::new(Some("-V"), Some("--version"), None, "Print Python version"),
    FlagSpec::new(
        Some("-O"),
        None,
        None,
        "Remove assert statements and optimize",
    ),
    FlagSpec::new(Some("-W"), None, Some("<action>"), "Warning control"),
];

const MAKE_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-j"),
        Some("--jobs"),
        Some("<n>"),
        "Allow N parallel jobs",
    ),
    FlagSpec::new(
        Some("-f"),
        Some("--file"),
        Some("<Makefile>"),
        "Read specified Makefile",
    ),
    FlagSpec::new(
        Some("-C"),
        Some("--directory"),
        Some("<dir>"),
        "Change directory before reading Makefile",
    ),
    FlagSpec::new(
        Some("-n"),
        Some("--dry-run"),
        None,
        "Print commands without executing",
    ),
    FlagSpec::new(
        Some("-B"),
        Some("--always-make"),
        None,
        "Unconditionally make all targets",
    ),
    FlagSpec::new(
        Some("-k"),
        Some("--keep-going"),
        None,
        "Keep going after target errors",
    ),
    FlagSpec::new(Some("-s"), Some("--silent"), None, "Do not echo recipes"),
];

const JOURNALCTL_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-u"),
        Some("--unit"),
        Some("<unit>"),
        "Show logs for systemd unit",
    ),
    FlagSpec::new(
        Some("-f"),
        Some("--follow"),
        None,
        "Follow new journal entries",
    ),
    FlagSpec::new(
        Some("-n"),
        Some("--lines"),
        Some("<n>"),
        "Number of recent log entries",
    ),
    FlagSpec::new(
        Some("-e"),
        Some("--pager-end"),
        None,
        "Jump immediately to end",
    ),
    FlagSpec::new(
        Some("-b"),
        Some("--boot"),
        None,
        "Show messages from current boot",
    ),
    FlagSpec::new(
        Some("-p"),
        Some("--priority"),
        Some("<err|warn|info>"),
        "Filter by log priority",
    ),
    FlagSpec::new(
        None,
        Some("--since"),
        Some("<time>"),
        "Entries since timestamp (e.g. '1 hour ago')",
    ),
    FlagSpec::long_only("--no-pager", "Print directly without pager"),
];

const RSYNC_FLAGS: &[FlagSpec] = &[
    FlagSpec::new(
        Some("-a"),
        Some("--archive"),
        None,
        "Archive mode (recursive + preserve metadata)",
    ),
    FlagSpec::new(Some("-v"), Some("--verbose"), None, "Increase verbosity"),
    FlagSpec::new(
        Some("-z"),
        Some("--compress"),
        None,
        "Compress file data during transfer",
    ),
    FlagSpec::new(
        Some("-P"),
        None,
        None,
        "Show progress and keep partial files",
    ),
    FlagSpec::new(
        Some("-n"),
        Some("--dry-run"),
        None,
        "Perform trial run with no changes",
    ),
    FlagSpec::long_only("--delete", "Delete extraneous files from destination"),
    FlagSpec::new(
        None,
        Some("--exclude"),
        Some("<pattern>"),
        "Exclude files matching pattern",
    ),
    FlagSpec::new(
        Some("-e"),
        Some("--rsh"),
        Some("<ssh ...>"),
        "Specify remote shell command",
    ),
];

/// Complete built-in CLI specification catalog.
pub static COMMAND_SPECS: &[CliCommandSpec] = &[
    CliCommandSpec {
        name: "git",
        aliases: &["g"],
        description: "Distributed version control system",
        expects_path: false,
        flags: &[
            FlagSpec::new(
                Some("-C"),
                None,
                Some("<path>"),
                "Run as if git was started in <path>",
            ),
            FlagSpec::new(
                Some("-c"),
                None,
                Some("<key=val>"),
                "Pass configuration parameter",
            ),
            FlagSpec::long_only("--no-pager", "Do not pipe output into a pager"),
            FlagSpec::long_only("--version", "Print git version"),
        ],
        subcommands: GIT_SUBCOMMANDS,
    },
    cmd(
        "docker",
        "Container runtime and image toolkit",
        false,
        &[
            FlagSpec::new(
                Some("-H"),
                Some("--host"),
                Some("<url>"),
                "Daemon socket to connect to",
            ),
            FlagSpec::new(
                Some("-c"),
                Some("--context"),
                Some("<ctx>"),
                "Name of Docker context",
            ),
            FlagSpec::long_only("--version", "Print Docker version"),
        ],
        DOCKER_SUBCOMMANDS,
    ),
    CliCommandSpec {
        name: "kubectl",
        aliases: &["k"],
        description: "Kubernetes cluster CLI",
        expects_path: false,
        flags: &[
            FlagSpec::new(
                Some("-n"),
                Some("--namespace"),
                Some("<ns>"),
                "Target namespace",
            ),
            FlagSpec::new(
                None,
                Some("--context"),
                Some("<ctx>"),
                "Kubeconfig context to use",
            ),
            FlagSpec::new(
                None,
                Some("--kubeconfig"),
                Some("<file>"),
                "Path to kubeconfig file",
            ),
        ],
        subcommands: KUBECTL_SUBCOMMANDS,
    },
    cmd(
        "cargo",
        "Rust package manager and build system",
        false,
        &[
            FlagSpec::long_only("--version", "Print Cargo version"),
            FlagSpec::new(Some("-v"), Some("--verbose"), None, "Use verbose output"),
            FlagSpec::new(
                Some("-q"),
                Some("--quiet"),
                None,
                "Do not print cargo log messages",
            ),
        ],
        CARGO_SUBCOMMANDS,
    ),
    cmd(
        "npm",
        "Node.js package manager",
        false,
        &[],
        NPM_SUBCOMMANDS,
    ),
    cmd(
        "pnpm",
        "Fast, disk-efficient Node.js package manager",
        false,
        &[],
        PNPM_SUBCOMMANDS,
    ),
    cmd("ssh", "OpenSSH remote login client", false, SSH_FLAGS, &[]),
    cmd("scp", "Secure copy files over SSH", true, SCP_FLAGS, &[]),
    cmd(
        "sftp",
        "Interactive SFTP file transfer client",
        true,
        SFTP_FLAGS,
        &[],
    ),
    cmd(
        "systemctl",
        "Control systemd system and service manager",
        false,
        SYSTEMCTL_FLAGS,
        SYSTEMCTL_SUBCOMMANDS,
    ),
    cmd(
        "tar",
        "Create, list, or extract tape archives",
        true,
        TAR_FLAGS,
        &[],
    ),
    cmd(
        "grep",
        "Search files for lines matching a pattern",
        true,
        GREP_FLAGS,
        &[],
    ),
    cmd(
        "rg",
        "Ripgrep — fast recursive line-oriented search",
        true,
        RG_FLAGS,
        &[],
    ),
    cmd(
        "find",
        "Search for files in a directory hierarchy",
        true,
        FIND_FLAGS,
        &[],
    ),
    cmd("ls", "List directory contents", true, LS_FLAGS, &[]),
    cmd("cd", "Change active working directory", true, &[], &[]),
    cmd(
        "curl",
        "Transfer data from or to a server",
        false,
        CURL_FLAGS,
        &[],
    ),
    CliCommandSpec {
        name: "python",
        aliases: &["python3", "py"],
        description: "Python interpreter",
        expects_path: true,
        flags: PYTHON_FLAGS,
        subcommands: &[],
    },
    cmd(
        "go",
        "Go toolchain (build, test, mod, run)",
        false,
        &[],
        GO_SUBCOMMANDS,
    ),
    cmd(
        "rustup",
        "Rust toolchain manager",
        false,
        &[],
        RUSTUP_SUBCOMMANDS,
    ),
    cmd("make", "GNU Make build automation", true, MAKE_FLAGS, &[]),
    cmd("tmux", "Terminal multiplexer", false, &[], TMUX_SUBCOMMANDS),
    cmd(
        "journalctl",
        "Query systemd journal logs",
        false,
        JOURNALCTL_FLAGS,
        &[],
    ),
    cmd(
        "rsync",
        "Fast incremental remote/local file sync",
        true,
        RSYNC_FLAGS,
        &[],
    ),
    cmd(
        "cat",
        "Concatenate and print file contents",
        true,
        &[FlagSpec::new(
            Some("-n"),
            Some("--number"),
            None,
            "Number all output lines",
        )],
        &[],
    ),
    cmd(
        "head",
        "Output the first part of files",
        true,
        &[FlagSpec::new(
            Some("-n"),
            Some("--lines"),
            Some("<n>"),
            "Print first n lines",
        )],
        &[],
    ),
    cmd(
        "tail",
        "Output the last part of files",
        true,
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--follow"),
                None,
                "Follow appended data as file grows",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--lines"),
                Some("<n>"),
                "Output last n lines",
            ),
        ],
        &[],
    ),
    cmd(
        "less",
        "Interactive file pager",
        true,
        &[
            FlagSpec::new(
                Some("-R"),
                Some("--RAW-CONTROL-CHARS"),
                None,
                "Render ANSI color codes",
            ),
            FlagSpec::new(
                Some("-S"),
                Some("--chop-long-lines"),
                None,
                "Disable line wrapping",
            ),
        ],
        &[],
    ),
    cmd(
        "cp",
        "Copy files and directories",
        true,
        &[
            FlagSpec::new(
                Some("-r"),
                Some("--recursive"),
                None,
                "Copy directories recursively",
            ),
            FlagSpec::new(
                Some("-a"),
                Some("--archive"),
                None,
                "Preserve all attributes",
            ),
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Overwrite existing destinations",
            ),
            FlagSpec::new(
                Some("-v"),
                Some("--verbose"),
                None,
                "Explain what is being done",
            ),
        ],
        &[],
    ),
    cmd(
        "mv",
        "Move or rename files and directories",
        true,
        &[
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Do not prompt before overwriting",
            ),
            FlagSpec::new(
                Some("-i"),
                Some("--interactive"),
                None,
                "Prompt before overwrite",
            ),
            FlagSpec::new(Some("-v"), Some("--verbose"), None, "Verbose output"),
        ],
        &[],
    ),
    cmd(
        "rm",
        "Remove files or directories",
        true,
        &[
            FlagSpec::new(
                Some("-r"),
                Some("--recursive"),
                None,
                "Remove directories recursively",
            ),
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Ignore nonexistent files, never prompt",
            ),
            FlagSpec::new(Some("-i"), None, None, "Prompt before every removal"),
        ],
        &[],
    ),
    cmd(
        "mkdir",
        "Create directories",
        true,
        &[FlagSpec::new(
            Some("-p"),
            Some("--parents"),
            None,
            "Create parent directories as needed",
        )],
        &[],
    ),
    cmd(
        "chmod",
        "Change file access permissions",
        true,
        &[FlagSpec::new(
            Some("-R"),
            Some("--recursive"),
            None,
            "Change files and directories recursively",
        )],
        &[],
    ),
    cmd(
        "chown",
        "Change file owner and group",
        true,
        &[FlagSpec::new(
            Some("-R"),
            Some("--recursive"),
            None,
            "Operate recursively",
        )],
        &[],
    ),
    cmd(
        "jq",
        "Command-line JSON processor",
        true,
        &[
            FlagSpec::new(
                Some("-r"),
                Some("--raw-output"),
                None,
                "Output raw strings without quotes",
            ),
            FlagSpec::new(
                Some("-c"),
                Some("--compact-output"),
                None,
                "Compact single-line JSON",
            ),
            FlagSpec::new(
                Some("-e"),
                Some("--exit-status"),
                None,
                "Set exit code based on output",
            ),
        ],
        &[],
    ),
    cmd(
        "ps",
        "Report snapshot of current processes",
        false,
        &[
            FlagSpec::short_only("-ef", "Full-format listing of all processes"),
            FlagSpec::short_only("aux", "BSD-style listing of all processes"),
        ],
        &[],
    ),
    cmd(
        "kill",
        "Send a signal to a process",
        false,
        &[
            FlagSpec::short_only("-9", "Force terminate (SIGKILL)"),
            FlagSpec::short_only("-15", "Graceful terminate (SIGTERM)"),
            FlagSpec::new(Some("-l"), None, None, "List signal names"),
        ],
        &[],
    ),
    cmd(
        "ss",
        "Investigate listening and active sockets",
        false,
        &[
            FlagSpec::short_only("-tulpn", "TCP/UDP listening sockets with process names"),
            FlagSpec::new(
                Some("-l"),
                Some("--listening"),
                None,
                "Show listening sockets",
            ),
            FlagSpec::new(
                Some("-n"),
                Some("--numeric"),
                None,
                "Do not resolve service names",
            ),
            FlagSpec::new(
                Some("-p"),
                Some("--processes"),
                None,
                "Show process using socket",
            ),
        ],
        &[],
    ),
    cmd(
        "df",
        "Report file system disk space usage",
        false,
        &[
            FlagSpec::new(
                Some("-h"),
                Some("--human-readable"),
                None,
                "Human-readable sizes",
            ),
            FlagSpec::new(
                Some("-T"),
                Some("--print-type"),
                None,
                "Print filesystem type",
            ),
        ],
        &[],
    ),
    cmd(
        "du",
        "Estimate file and directory disk usage",
        true,
        &[
            FlagSpec::new(
                Some("-s"),
                Some("--summarize"),
                None,
                "Display only a total per argument",
            ),
            FlagSpec::new(
                Some("-h"),
                Some("--human-readable"),
                None,
                "Human-readable sizes",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--max-depth"),
                Some("<n>"),
                "Maximum directory depth",
            ),
        ],
        &[],
    ),
    cmd(
        "free",
        "Display amount of free and used memory",
        false,
        &[
            FlagSpec::new(Some("-h"), Some("--human"), None, "Human-readable units"),
            FlagSpec::new(Some("-m"), Some("--mebi"), None, "Display output in MiB"),
        ],
        &[],
    ),
    cmd(
        "ping",
        "Send ICMP echo requests to network host",
        false,
        &[
            FlagSpec::new(
                Some("-c"),
                None,
                Some("<count>"),
                "Stop after count replies",
            ),
            FlagSpec::new(Some("-i"), None, Some("<sec>"), "Interval between packets"),
        ],
        &[],
    ),
    cmd(
        "dig",
        "DNS lookup utility",
        false,
        &[
            FlagSpec::long_only("+short", "Terse answer output"),
            FlagSpec::long_only("+trace", "Trace delegation path from root"),
        ],
        &[],
    ),
    cmd("htop", "Interactive process viewer", false, &[], &[]),
    cmd(
        "env",
        "Run a command in a modified environment",
        false,
        &[],
        &[],
    ),
    cmd("which", "Locate a command binary in PATH", false, &[], &[]),
    cmd(
        "sed",
        "Stream editor for filtering and transforming text",
        true,
        &[
            FlagSpec::new(Some("-i"), Some("--in-place"), None, "Edit files in place"),
            FlagSpec::new(
                Some("-E"),
                Some("--regexp-extended"),
                None,
                "Use extended regex",
            ),
        ],
        &[],
    ),
    cmd(
        "awk",
        "Pattern scanning and text processing language",
        true,
        &[FlagSpec::new(
            Some("-F"),
            None,
            Some("<sep>"),
            "Field separator",
        )],
        &[],
    ),
    cmd(
        "unzip",
        "Extract compressed files in a ZIP archive",
        true,
        &[
            FlagSpec::new(
                Some("-d"),
                None,
                Some("<dir>"),
                "Extract into target directory",
            ),
            FlagSpec::new(
                Some("-l"),
                None,
                None,
                "List archive files without extracting",
            ),
        ],
        &[],
    ),
    cmd(
        "zip",
        "Package and compress files into a ZIP archive",
        true,
        &[FlagSpec::new(
            Some("-r"),
            None,
            None,
            "Travel directory structure recursively",
        )],
        &[],
    ),
    cmd(
        "openssl",
        "OpenSSL cryptographic and TLS toolkit",
        false,
        &[],
        &[
            SubcommandSpec::simple(
                "s_client",
                "Connect to TLS server and inspect certificate",
                &[
                    FlagSpec::new(
                        Some("-connect"),
                        None,
                        Some("<host:port>"),
                        "Target host and port",
                    ),
                    FlagSpec::new(Some("-servername"), None, Some("<sni>"), "TLS SNI hostname"),
                ],
            ),
            SubcommandSpec::simple(
                "x509",
                "Certificate display and signing utility",
                &[
                    FlagSpec::new(Some("-in"), None, Some("<cert>"), "Input certificate file"),
                    FlagSpec::short_only("-text", "Print certificate in human-readable form"),
                    FlagSpec::short_only("-noout", "Prevent output of encoded certificate"),
                ],
            ),
            SubcommandSpec::simple(
                "rand",
                "Generate pseudo-random bytes",
                &[
                    FlagSpec::short_only("-hex", "Hexadecimal output"),
                    FlagSpec::short_only("-base64", "Base64 output"),
                ],
            ),
        ],
    ),
    cmd(
        "gh",
        "GitHub CLI",
        false,
        &[],
        &[
            SubcommandSpec::simple("pr", "Manage pull requests", &[]),
            SubcommandSpec::simple("issue", "Manage issues", &[]),
            SubcommandSpec::simple("repo", "Manage repositories", &[]),
            SubcommandSpec::simple("run", "View GitHub Actions workflow runs", &[]),
            SubcommandSpec::simple("auth", "Authenticate with GitHub", &[]),
        ],
    ),
    cmd(
        "helm",
        "Kubernetes package manager",
        false,
        &[],
        &[
            SubcommandSpec::simple("install", "Install a Helm chart", &[]),
            SubcommandSpec::simple(
                "upgrade",
                "Upgrade a release",
                &[
                    FlagSpec::long_only("--install", "Install if release does not exist"),
                    FlagSpec::new(
                        Some("-n"),
                        Some("--namespace"),
                        Some("<ns>"),
                        "Target namespace",
                    ),
                    FlagSpec::new(
                        Some("-f"),
                        Some("--values"),
                        Some("<yaml>"),
                        "Values YAML file",
                    ),
                ],
            ),
            SubcommandSpec::simple("list", "List Helm releases", &[]),
            SubcommandSpec::simple("uninstall", "Uninstall a release", &[]),
            SubcommandSpec::simple("repo", "Manage chart repositories", &[]),
            SubcommandSpec::simple("template", "Locally render chart templates", &[]),
        ],
    ),
    cmd(
        "terraform",
        "Infrastructure as Code CLI",
        false,
        &[],
        &[
            SubcommandSpec::simple("init", "Initialize working directory", &[]),
            SubcommandSpec::simple("plan", "Show execution plan", &[]),
            SubcommandSpec::simple(
                "apply",
                "Apply infrastructure changes",
                &[FlagSpec::long_only(
                    "-auto-approve",
                    "Skip interactive approval",
                )],
            ),
            SubcommandSpec::simple("destroy", "Destroy managed infrastructure", &[]),
            SubcommandSpec::simple("validate", "Validate configuration syntax", &[]),
            SubcommandSpec::simple("fmt", "Format Terraform files", &[]),
            SubcommandSpec::simple("state", "Inspect or modify state", &[]),
        ],
    ),
    cmd(
        "node",
        "Node.js JavaScript runtime",
        true,
        &[
            FlagSpec::new(
                Some("-e"),
                Some("--eval"),
                Some("<code>"),
                "Evaluate JavaScript string",
            ),
            FlagSpec::new(Some("-v"), Some("--version"), None, "Print Node.js version"),
            FlagSpec::long_only("--watch", "Restart process when imported files change"),
        ],
        &[],
    ),
    cmd(
        "uv",
        "Fast Python package and project manager",
        false,
        &[],
        &[
            SubcommandSpec::simple("run", "Run a command or script in project environment", &[]),
            SubcommandSpec::simple("sync", "Sync project environment with lockfile", &[]),
            SubcommandSpec::simple("add", "Add dependencies to project", &[]),
            SubcommandSpec::simple("venv", "Create a virtual environment", &[]),
            SubcommandSpec::simple("pip", "Manage packages with pip-compatible interface", &[]),
        ],
    ),
    cmd(
        "winget",
        "Windows Package Manager CLI",
        false,
        &[],
        &[
            SubcommandSpec::simple("install", "Install the given package", &[]),
            SubcommandSpec::simple(
                "upgrade",
                "Upgrade installed packages",
                &[
                    FlagSpec::long_only("--all", "Upgrade all available packages"),
                    FlagSpec::long_only("--id", "Filter package by exact ID"),
                ],
            ),
            SubcommandSpec::simple("uninstall", "Uninstall a package", &[]),
            SubcommandSpec::simple("search", "Search for packages", &[]),
            SubcommandSpec::simple("list", "Display installed packages", &[]),
            SubcommandSpec::simple("show", "Show package metadata", &[]),
            SubcommandSpec::simple("source", "Manage package sources", &[]),
            SubcommandSpec::simple_with_path("export", "Export installed packages to JSON", &[]),
            SubcommandSpec::simple_with_path("import", "Install packages from JSON file", &[]),
        ],
    ),
    cmd(
        "bun",
        "Fast all-in-one JavaScript runtime & toolkit",
        true,
        &[],
        &[
            SubcommandSpec::simple("run", "Run a script or file", &[]),
            SubcommandSpec::simple("install", "Install dependencies", &[]),
            SubcommandSpec::simple("add", "Add a dependency", &[]),
            SubcommandSpec::simple("remove", "Remove a dependency", &[]),
            SubcommandSpec::simple("test", "Run unit tests", &[]),
            SubcommandSpec::simple("build", "Bundle source files", &[]),
            SubcommandSpec::simple("dev", "Run development server", &[]),
            SubcommandSpec::simple("x", "Execute a package binary", &[]),
            SubcommandSpec::simple("create", "Scaffold a new project", &[]),
            SubcommandSpec::simple("upgrade", "Upgrade Bun runtime", &[]),
        ],
    ),
    cmd(
        "yarn",
        "Yarn JavaScript package manager",
        false,
        &[],
        &[
            SubcommandSpec::simple("add", "Add a dependency", &[]),
            SubcommandSpec::simple("remove", "Remove a dependency", &[]),
            SubcommandSpec::simple("install", "Install project dependencies", &[]),
            SubcommandSpec::simple("run", "Run a package script", &[]),
            SubcommandSpec::simple("build", "Build project", &[]),
            SubcommandSpec::simple("test", "Run tests", &[]),
            SubcommandSpec::simple("dev", "Start development server", &[]),
            SubcommandSpec::simple("dlx", "Run a package without installing", &[]),
        ],
    ),
    cmd(
        "npx",
        "Execute npm package binaries",
        false,
        &[
            FlagSpec::new(
                Some("-y"),
                Some("--yes"),
                None,
                "Auto-confirm package install",
            ),
            FlagSpec::new(
                Some("-p"),
                Some("--package"),
                Some("<pkg>"),
                "Specify package to run",
            ),
        ],
        &[],
    ),
    CliCommandSpec {
        name: "pip",
        aliases: &["pip3"],
        description: "Python package installer",
        expects_path: false,
        flags: &[],
        subcommands: &[
            SubcommandSpec::simple(
                "install",
                "Install Python packages",
                &[
                    FlagSpec::new(
                        Some("-r"),
                        Some("--requirement"),
                        Some("<file>"),
                        "Requirements file",
                    ),
                    FlagSpec::new(
                        Some("-U"),
                        Some("--upgrade"),
                        None,
                        "Upgrade packages to newest",
                    ),
                    FlagSpec::new(
                        Some("-e"),
                        Some("--editable"),
                        Some("<path>"),
                        "Install project in editable mode",
                    ),
                ],
            ),
            SubcommandSpec::simple("uninstall", "Uninstall packages", &[]),
            SubcommandSpec::simple("list", "List installed packages", &[]),
            SubcommandSpec::simple(
                "freeze",
                "Output installed packages in requirements format",
                &[],
            ),
            SubcommandSpec::simple("show", "Show information about installed packages", &[]),
            SubcommandSpec::simple("search", "Search PyPI packages", &[]),
            SubcommandSpec::simple("check", "Verify installed package dependencies", &[]),
            SubcommandSpec::simple("cache", "Inspect or purge pip wheel cache", &[]),
        ],
    },
    cmd(
        "wsl",
        "Windows Subsystem for Linux CLI",
        false,
        &[
            FlagSpec::new(
                Some("-l"),
                Some("--list"),
                None,
                "List installed distributions",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--distribution"),
                Some("<distro>"),
                "Run specified distribution",
            ),
            FlagSpec::new(
                Some("-u"),
                Some("--user"),
                Some("<user>"),
                "Run as specified user",
            ),
            FlagSpec::new(Some("-e"), Some("--exec"), Some("<cmd>"), "Execute command"),
            FlagSpec::long_only("--install", "Install WSL or distribution"),
            FlagSpec::long_only("--shutdown", "Terminate all running distributions"),
            FlagSpec::new(
                None,
                Some("--terminate"),
                Some("<distro>"),
                "Terminate a distribution",
            ),
            FlagSpec::long_only("--status", "Show WSL status"),
            FlagSpec::long_only("--update", "Update WSL kernel and components"),
        ],
        &[],
    ),
    cmd(
        "code",
        "Visual Studio Code editor CLI",
        true,
        &[
            FlagSpec::new(
                Some("-r"),
                Some("--reuse-window"),
                None,
                "Reuse last window",
            ),
            FlagSpec::new(Some("-n"), Some("--new-window"), None, "Open a new window"),
            FlagSpec::new(
                Some("-g"),
                Some("--goto"),
                Some("<file:line>"),
                "Open file at line",
            ),
            FlagSpec::new(
                Some("-d"),
                Some("--diff"),
                Some("<a b>"),
                "Compare two files",
            ),
            FlagSpec::new(Some("-w"), Some("--wait"), None, "Wait for files to close"),
        ],
        &[],
    ),
    CliCommandSpec {
        name: "vim",
        aliases: &["nvim", "vi"],
        description: "Modal terminal text editor",
        expects_path: true,
        flags: &[],
        subcommands: &[],
    },
    CliCommandSpec {
        name: "pwsh",
        aliases: &["powershell"],
        description: "PowerShell cross-platform shell",
        expects_path: true,
        flags: &[
            FlagSpec::long_only("-NoProfile", "Do not load PowerShell profile"),
            FlagSpec::new(
                Some("-c"),
                Some("-Command"),
                Some("<script>"),
                "Execute command string",
            ),
            FlagSpec::new(Some("-f"), Some("-File"), Some("<path>"), "Run script file"),
            FlagSpec::new(
                None,
                Some("-ExecutionPolicy"),
                Some("<policy>"),
                "Set script execution policy",
            ),
            FlagSpec::long_only("-Version", "Display PowerShell version"),
        ],
        subcommands: &[],
    },
    cmd(
        "dotnet",
        ".NET SDK CLI",
        false,
        &[],
        &[
            SubcommandSpec::simple_with_path("build", "Build a .NET project", &[]),
            SubcommandSpec::simple_with_path("run", "Build and run a .NET project", &[]),
            SubcommandSpec::simple_with_path("test", "Run unit tests", &[]),
            SubcommandSpec::simple_with_path("publish", "Publish application for deployment", &[]),
            SubcommandSpec::simple("restore", "Restore NuGet dependencies", &[]),
            SubcommandSpec::simple("add", "Add package or reference", &[]),
            SubcommandSpec::simple("clean", "Clean build outputs", &[]),
            SubcommandSpec::simple("new", "Create a new .NET project from template", &[]),
            SubcommandSpec::simple("watch", "Run command on file changes", &[]),
        ],
    ),
    cmd(
        "just",
        "Command runner for project recipes",
        false,
        &[
            FlagSpec::new(Some("-l"), Some("--list"), None, "List available recipes"),
            FlagSpec::long_only("--choose", "Select recipe interactively"),
            FlagSpec::new(
                Some("-n"),
                Some("--dry-run"),
                None,
                "Print recipe commands without running",
            ),
        ],
        &[],
    ),
    cmd(
        "cmake",
        "Cross-platform build system generator",
        true,
        &[
            FlagSpec::new(Some("-B"), None, Some("<dir>"), "Build directory"),
            FlagSpec::new(Some("-S"), None, Some("<dir>"), "Source directory"),
            FlagSpec::new(
                None,
                Some("--build"),
                Some("<dir>"),
                "Build generated project",
            ),
            FlagSpec::new(
                None,
                Some("--install"),
                Some("<dir>"),
                "Install built targets",
            ),
            FlagSpec::new(Some("-G"), None, Some("<gen>"), "Build system generator"),
            FlagSpec::long_only("-DCMAKE_BUILD_TYPE=Release", "Configure Release build"),
        ],
        &[],
    ),
    cmd(
        "podman",
        "Daemonless container engine CLI",
        false,
        &[],
        DOCKER_SUBCOMMANDS,
    ),
    cmd(
        "brew",
        "Homebrew package manager",
        false,
        &[],
        &[
            SubcommandSpec::simple("install", "Install a formula or cask", &[]),
            SubcommandSpec::simple("uninstall", "Uninstall a formula or cask", &[]),
            SubcommandSpec::simple("upgrade", "Upgrade outdated packages", &[]),
            SubcommandSpec::simple("update", "Fetch newest Homebrew definitions", &[]),
            SubcommandSpec::simple("search", "Search formulae and casks", &[]),
            SubcommandSpec::simple("list", "List installed packages", &[]),
            SubcommandSpec::simple("info", "Display package information", &[]),
            SubcommandSpec::simple("services", "Manage background services", &[]),
            SubcommandSpec::simple("cleanup", "Remove stale downloads and versions", &[]),
        ],
    ),
    cmd(
        "apt",
        "Debian/Ubuntu package manager",
        false,
        &[],
        &[
            SubcommandSpec::simple("update", "Update package index", &[]),
            SubcommandSpec::simple("upgrade", "Upgrade installed packages", &[]),
            SubcommandSpec::simple("install", "Install packages", &[]),
            SubcommandSpec::simple("remove", "Remove packages", &[]),
            SubcommandSpec::simple("purge", "Remove packages and config files", &[]),
            SubcommandSpec::simple("search", "Search package descriptions", &[]),
            SubcommandSpec::simple("show", "Show package details", &[]),
            SubcommandSpec::simple("autoremove", "Remove unused dependencies", &[]),
            SubcommandSpec::simple("list", "List packages", &[]),
        ],
    ),
    cmd(
        "pacman",
        "Arch Linux package manager",
        false,
        &[
            FlagSpec::short_only("-S", "Sync/install packages"),
            FlagSpec::short_only("-Syu", "Full system upgrade"),
            FlagSpec::short_only("-Rns", "Remove package and unused deps"),
            FlagSpec::short_only("-Ss", "Search remote repositories"),
            FlagSpec::short_only("-Qs", "Search installed packages"),
            FlagSpec::short_only("-Qi", "Show installed package info"),
            FlagSpec::short_only("-Ql", "List files owned by package"),
        ],
        &[],
    ),
    cmd(
        "nix",
        "Nix package and reproducible environment CLI",
        false,
        &[],
        &[
            SubcommandSpec::simple("develop", "Enter flake development shell", &[]),
            SubcommandSpec::simple("build", "Build a flake output or derivation", &[]),
            SubcommandSpec::simple("run", "Run a Nix application", &[]),
            SubcommandSpec::simple("shell", "Start shell with packages", &[]),
            SubcommandSpec::simple("flake", "Manage Nix flakes", &[]),
            SubcommandSpec::simple("search", "Search nixpkgs packages", &[]),
            SubcommandSpec::simple("profile", "Manage user profile packages", &[]),
            SubcommandSpec::simple("store", "Inspect or optimize Nix store", &[]),
        ],
    ),
    cmd(
        "touch",
        "Create empty file or update timestamps",
        true,
        &[],
        &[],
    ),
    cmd(
        "ln",
        "Create hard or symbolic links",
        true,
        &[
            FlagSpec::new(Some("-s"), Some("--symbolic"), None, "Create symbolic link"),
            FlagSpec::new(
                Some("-f"),
                Some("--force"),
                None,
                "Overwrite existing target",
            ),
        ],
        &[],
    ),
    cmd(
        "echo",
        "Display text or environment values",
        false,
        &[],
        &[],
    ),
    cmd("dir", "List directory contents", true, &[], &[]),
    cmd(
        "fd",
        "Fast user-friendly alternative to find",
        true,
        &[],
        &[],
    ),
    cmd("bat", "Cat clone with syntax highlighting", true, &[], &[]),
    cmd("eza", "Modern replacement for ls", true, &[], &[]),
    cmd(
        "ffmpeg",
        "Audio/video converter and processor",
        true,
        &[
            FlagSpec::new(Some("-i"), None, Some("<input>"), "Input media file"),
            FlagSpec::new(Some("-c"), None, Some("<codec>"), "Stream codec"),
            FlagSpec::short_only("-y", "Overwrite output without asking"),
        ],
        &[],
    ),
];

/// Looks up a command specification by primary name or alias (case-insensitive, strips
/// `.exe`/`.cmd`/`.bat` suffixes).
pub fn lookup_command(name: &str) -> Option<&'static CliCommandSpec> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let normalized = strip_windows_exec_ext(base);
    COMMAND_SPECS.iter().find(|spec| {
        spec.name.eq_ignore_ascii_case(normalized)
            || spec
                .aliases
                .iter()
                .any(|a| a.eq_ignore_ascii_case(normalized))
    })
}

#[inline]
fn strip_windows_exec_ext(name: &str) -> &str {
    if name.len() > 4 {
        let tail = &name[name.len() - 4..];
        if tail.eq_ignore_ascii_case(".exe")
            || tail.eq_ignore_ascii_case(".cmd")
            || tail.eq_ignore_ascii_case(".bat")
        {
            return &name[..name.len() - 4];
        }
    }
    name
}

#[inline]
fn flag_takes_value(arg: &str, cmd_flags: &[FlagSpec], active_flags: &[FlagSpec]) -> bool {
    if arg.contains('=') {
        return false;
    }
    if active_flags
        .iter()
        .chain(cmd_flags.iter())
        .any(|f| f.arg_hint.is_some() && (f.short == Some(arg) || f.long == Some(arg)))
    {
        return true;
    }
    matches!(
        arg,
        "-f" | "-n"
            | "-C"
            | "-p"
            | "-u"
            | "--file"
            | "--namespace"
            | "--context"
            | "--project-name"
            | "--config"
            | "--kubeconfig"
            | "--directory"
            | "--manifest-path"
    )
}

/// Resolves the deepest matching nested subcommand chain along non-flag arguments,
/// skipping values consumed by option flags (e.g. `docker compose -f compose.yml up`).
///
/// Returns `(matched_subcommand_if_any, active_subcommands_slice, active_flags_slice)`.
pub fn resolve_subcommand_chain<'a>(
    spec: &'a CliCommandSpec,
    prior_args: &[String],
) -> (
    Option<&'a SubcommandSpec>,
    &'a [SubcommandSpec],
    &'a [FlagSpec],
) {
    let mut current_sub: Option<&'a SubcommandSpec> = None;
    let mut subs = spec.subcommands;
    let mut flags = spec.flags;
    let mut skip_next_arg = false;

    for arg in prior_args {
        if skip_next_arg {
            skip_next_arg = false;
            continue;
        }
        if arg.starts_with('-') {
            skip_next_arg = flag_takes_value(arg, spec.flags, flags);
            continue;
        }
        if let Some(found) = subs.iter().find(|s| s.matches_token(arg)) {
            current_sub = Some(found);
            subs = found.subcommands;
            flags = found.flags;
        } else if current_sub.is_some() {
            // Positional argument after matched subcommand
            subs = &[];
            break;
        }
    }

    (current_sub, subs, flags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_all_required_core_cli_tools() {
        for tool in [
            "git",
            "docker",
            "kubectl",
            "cargo",
            "npm",
            "pnpm",
            "ssh",
            "scp",
            "sftp",
            "systemctl",
            "tar",
            "grep",
            "rg",
            "find",
            "ls",
            "cd",
            "curl",
            "python",
            "go",
            "rustup",
            "make",
            "tmux",
        ] {
            assert!(
                lookup_command(tool).is_some(),
                "missing CLI spec for required command '{tool}'"
            );
        }
        // Alias & Windows .exe resolution
        assert_eq!(lookup_command("python3").unwrap().name, "python");
        assert_eq!(lookup_command("git.exe").unwrap().name, "git");
        assert_eq!(lookup_command("/usr/bin/cargo").unwrap().name, "cargo");
    }

    #[test]
    fn nested_subcommand_resolution_handles_git_stash_and_docker_compose() {
        let git = lookup_command("git").unwrap();
        let (sub, subs, _) = resolve_subcommand_chain(git, &["stash".to_string()]);
        assert_eq!(sub.unwrap().name, "stash");
        assert!(subs.iter().any(|s| s.name == "pop"));

        let (sub2, _, flags2) =
            resolve_subcommand_chain(git, &["stash".to_string(), "push".to_string()]);
        assert_eq!(sub2.unwrap().name, "push");
        assert!(flags2.iter().any(|f| f.long == Some("--include-untracked")));

        let docker = lookup_command("docker").unwrap();
        let (dc, dc_subs, _) = resolve_subcommand_chain(docker, &["compose".to_string()]);
        assert_eq!(dc.unwrap().name, "compose");
        assert!(dc_subs.iter().any(|s| s.name == "up"));
    }
}
