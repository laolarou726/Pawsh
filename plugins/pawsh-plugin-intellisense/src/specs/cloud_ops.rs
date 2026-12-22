//! Container, Kubernetes, cloud, infrastructure-as-code, and service management CLI specs.
//!
//! Includes `docker`, `docker-compose`, `podman`, `kubectl`, `helm`, `terraform`, `aws`,
//! `gcloud`, `az`, `systemctl` (`LINUX`), `journalctl` (`LINUX`), `nginx`, and `crontab` (`UNIX`).

use crate::types::{
    ArgSpec, CommandSpec, DynamicProviderKind, EnumValue, FlagSpec, PlatformFilter, SubcommandSpec,
    ValueSource,
};

// ---------------------------------------------------------------------------
// Shared Value Sources & Enumerations
// ---------------------------------------------------------------------------

const COMPOSE_SERVICES_OPT: ArgSpec = ArgSpec::variadic(
    "service",
    "Compose service name(s)",
    false,
    ValueSource::Dynamic(DynamicProviderKind::DockerComposeServices),
);
const COMPOSE_SERVICE_REQ: ArgSpec = ArgSpec::required(
    "service",
    "Compose service name",
    ValueSource::Dynamic(DynamicProviderKind::DockerComposeServices),
);
const KUBE_NS_ARG: ArgSpec = ArgSpec::required(
    "namespace",
    "Kubernetes namespace",
    ValueSource::Dynamic(DynamicProviderKind::KubeNamespaces),
);
const KUBE_CTX_ARG: ArgSpec = ArgSpec::required(
    "context",
    "Kubeconfig context name",
    ValueSource::Dynamic(DynamicProviderKind::KubeContexts),
);
const SYSTEMD_UNITS_REQ: ArgSpec = ArgSpec::variadic(
    "unit",
    "Systemd unit name(s)",
    true,
    ValueSource::Dynamic(DynamicProviderKind::SystemdUnits),
);
const SYSTEMD_UNIT_REQ: ArgSpec = ArgSpec::required(
    "unit",
    "Systemd unit name",
    ValueSource::Dynamic(DynamicProviderKind::SystemdUnits),
);

const KUBE_OUTPUT_ENUM: &[EnumValue] = &[
    EnumValue::new(
        "wide",
        "Plain-text table with extra columns (node, IP, etc.)",
    ),
    EnumValue::new("yaml", "YAML formatted API object"),
    EnumValue::new("json", "JSON formatted API object"),
    EnumValue::new("name", "Only print resource type/name"),
    EnumValue::new("jsonpath=", "Evaluate a JSONPath expression"),
];

const KUBE_RESOURCES_ENUM: &[EnumValue] = &[
    EnumValue::new("pods", "Kubernetes Pods (alias: po)"),
    EnumValue::new("deployments", "Deployments (alias: deploy)"),
    EnumValue::new("services", "Services (alias: svc)"),
    EnumValue::new("nodes", "Cluster Nodes (alias: no)"),
    EnumValue::new("namespaces", "Namespaces (alias: ns)"),
    EnumValue::new("ingresses", "Ingress rules (alias: ing)"),
    EnumValue::new("configmaps", "ConfigMaps (alias: cm)"),
    EnumValue::new("secrets", "Secrets"),
    EnumValue::new("statefulsets", "StatefulSets (alias: sts)"),
    EnumValue::new("daemonsets", "DaemonSets (alias: ds)"),
    EnumValue::new("jobs", "Batch Jobs"),
    EnumValue::new("cronjobs", "CronJobs (alias: cj)"),
    EnumValue::new("pvc", "PersistentVolumeClaims"),
    EnumValue::new("pv", "PersistentVolumes"),
    EnumValue::new("events", "Cluster Events (alias: ev)"),
    EnumValue::new("all", "All standard workload resources"),
];

const KUBE_DRY_RUN_ENUM: &[EnumValue] = &[
    EnumValue::new("none", "Disable dry-run and apply changes"),
    EnumValue::new("client", "Print objects without sending to server"),
    EnumValue::new("server", "Submit server-side dry-run without persisting"),
];

const DOCKER_RESTART_ENUM: &[EnumValue] = &[
    EnumValue::new("no", "Do not automatically restart"),
    EnumValue::new("on-failure", "Restart only on non-zero exit"),
    EnumValue::new("always", "Always restart container"),
    EnumValue::new("unless-stopped", "Always restart unless explicitly stopped"),
];

const DOCKER_PULL_ENUM: &[EnumValue] = &[
    EnumValue::new("missing", "Pull image only if not present locally"),
    EnumValue::new("always", "Always pull newest image"),
    EnumValue::new("never", "Never pull image from registry"),
];

const DOCKER_PROGRESS_ENUM: &[EnumValue] = &[
    EnumValue::new("auto", "Automatically pick TTY or plain output"),
    EnumValue::new("plain", "Show raw build output lines"),
    EnumValue::new("tty", "Interactive terminal progress"),
];

const DOCKER_LOG_LEVEL_ENUM: &[EnumValue] = &[
    EnumValue::new("debug", "Verbose debug output"),
    EnumValue::new("info", "Informational messages"),
    EnumValue::new("warn", "Warnings and errors"),
    EnumValue::new("error", "Errors only"),
    EnumValue::new("fatal", "Fatal errors only"),
];

const JOURNALCTL_PRIORITY_ENUM: &[EnumValue] = &[
    EnumValue::new("emerg", "0 — System is unusable"),
    EnumValue::new("alert", "1 — Action must be taken immediately"),
    EnumValue::new("crit", "2 — Critical conditions"),
    EnumValue::new("err", "3 — Error conditions"),
    EnumValue::new("warning", "4 — Warning conditions"),
    EnumValue::new("notice", "5 — Normal but significant condition"),
    EnumValue::new("info", "6 — Informational messages"),
    EnumValue::new("debug", "7 — Debug-level messages"),
];

const JOURNALCTL_OUTPUT_ENUM: &[EnumValue] = &[
    EnumValue::new("short", "Standard syslog-style lines"),
    EnumValue::new("short-iso", "Syslog lines with ISO-8601 timestamps"),
    EnumValue::new("cat", "Message text only, no metadata"),
    EnumValue::new("json", "One JSON object per line"),
    EnumValue::new("json-pretty", "Pretty-printed JSON objects"),
    EnumValue::new("verbose", "Full structured journal fields"),
];

const SYSTEMD_UNIT_TYPE_ENUM: &[EnumValue] = &[
    EnumValue::new("service", "System services"),
    EnumValue::new("socket", "Socket activation units"),
    EnumValue::new("timer", "Scheduled timer units"),
    EnumValue::new("target", "Synchronization targets"),
    EnumValue::new("mount", "Filesystem mount points"),
];

const SYSTEMD_STATE_ENUM: &[EnumValue] = &[
    EnumValue::new("running", "Currently running units"),
    EnumValue::new("failed", "Units in failed state"),
    EnumValue::new("active", "Active units"),
    EnumValue::new("inactive", "Inactive units"),
    EnumValue::new("dead", "Stopped/dead units"),
];

const NGINX_SIGNAL_ENUM: &[EnumValue] = &[
    EnumValue::new("reload", "Gracefully reload configuration"),
    EnumValue::new("stop", "Fast shutdown"),
    EnumValue::new("quit", "Graceful shutdown"),
    EnumValue::new("reopen", "Reopen log files"),
];

const AWS_OUTPUT_ENUM: &[EnumValue] = &[
    EnumValue::new("json", "JSON output"),
    EnumValue::new("yaml", "YAML output"),
    EnumValue::new("text", "Tab-delimited text"),
    EnumValue::new("table", "ASCII table output"),
];

const AZ_OUTPUT_ENUM: &[EnumValue] = &[
    EnumValue::new("json", "JSON output"),
    EnumValue::new("jsonc", "Colorized JSON output"),
    EnumValue::new("yaml", "YAML output"),
    EnumValue::new("table", "Human-readable table"),
    EnumValue::new("tsv", "Tab-separated values"),
    EnumValue::new("none", "Suppress output"),
];

const GCLOUD_FORMAT_ENUM: &[EnumValue] = &[
    EnumValue::new("json", "JSON output"),
    EnumValue::new("yaml", "YAML output"),
    EnumValue::new("table", "Tabular output"),
    EnumValue::new("value", "Raw unformatted values"),
];

// ---------------------------------------------------------------------------
// Docker, Docker Compose & Podman
// ---------------------------------------------------------------------------

const COMPOSE_GLOBAL_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-f"),
        Some("--file"),
        ArgSpec::required(
            "compose-file",
            "Compose YAML file",
            ValueSource::path_with_extensions(&["yml", "yaml"]),
        ),
        "Specify alternate compose file",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("-p"),
        Some("--project-name"),
        ArgSpec::required("name", "Project name", ValueSource::Freeform),
        "Specify alternate project name",
    ),
    FlagSpec::with_value(
        None,
        Some("--env-file"),
        ArgSpec::required("file", "Environment file", ValueSource::PATH_ANY),
        "Specify alternate environment file",
    ),
    FlagSpec::with_value(
        None,
        Some("--profile"),
        ArgSpec::required("profile", "Compose profile name", ValueSource::Freeform),
        "Enable a compose profile",
    )
    .repeatable(),
];

const COMPOSE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "up",
        "Create and start compose services",
        &[
            FlagSpec::bool_flag(Some("-d"), Some("--detach"), "Run containers in background")
                .common(),
            FlagSpec::long_only("--build", "Build images before starting containers").common(),
            FlagSpec::long_only("--force-recreate", "Recreate containers even if unchanged"),
            FlagSpec::long_only("--remove-orphans", "Remove undefined service containers"),
            FlagSpec::long_only("--no-deps", "Don't start linked services"),
            FlagSpec::long_only("--wait", "Wait for services to be running/healthy"),
        ],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "down",
        "Stop and remove compose containers and networks",
        &[
            FlagSpec::bool_flag(
                Some("-v"),
                Some("--volumes"),
                "Remove named and anonymous volumes",
            )
            .common(),
            FlagSpec::long_only("--remove-orphans", "Remove undefined service containers").common(),
            FlagSpec::with_value(
                None,
                Some("--rmi"),
                ArgSpec::required(
                    "type",
                    "Images to remove",
                    ValueSource::Enum(&[
                        EnumValue::new("all", "Remove all images used by any service"),
                        EnumValue::new("local", "Remove only images without a custom tag"),
                    ]),
                ),
                "Remove images used by services",
            ),
        ],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "logs",
        "View log output from compose services",
        &[
            FlagSpec::bool_flag(Some("-f"), Some("--follow"), "Follow log output").common(),
            FlagSpec::with_value(
                Some("-n"),
                Some("--tail"),
                ArgSpec::required("lines", "Lines from end", ValueSource::Freeform),
                "Number of lines to show from the end",
            )
            .common(),
            FlagSpec::bool_flag(Some("-t"), Some("--timestamps"), "Show timestamps"),
            FlagSpec::with_value(
                None,
                Some("--since"),
                ArgSpec::required(
                    "time",
                    "Timestamp or relative duration",
                    ValueSource::Freeform,
                ),
                "Show logs since timestamp",
            ),
        ],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "ps",
        "List compose containers",
        &[
            FlagSpec::bool_flag(Some("-a"), Some("--all"), "Show all stopped containers").common(),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Only display container IDs"),
            FlagSpec::long_only("--services", "Display service names only"),
            FlagSpec::with_value(
                None,
                Some("--format"),
                ArgSpec::required("fmt", "Output format", ValueSource::Freeform),
                "Format output (table, json)",
            ),
        ],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "restart",
        "Restart service containers",
        &[FlagSpec::with_value(
            Some("-t"),
            Some("--timeout"),
            ArgSpec::required("secs", "Shutdown timeout in seconds", ValueSource::Freeform),
            "Specify shutdown timeout",
        )],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "build",
        "Build or rebuild compose services",
        &[
            FlagSpec::long_only("--no-cache", "Do not use cache when building image").common(),
            FlagSpec::long_only("--pull", "Always attempt to pull a newer image"),
            FlagSpec::long_only("--parallel", "Build images in parallel"),
        ],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "exec",
        "Execute a command in a running service container",
        &[
            FlagSpec::short_only("-T", "Disable pseudo-TTY allocation"),
            FlagSpec::with_value(
                Some("-u"),
                Some("--user"),
                ArgSpec::required("user", "Run as user", ValueSource::Freeform),
                "Run command as specified user",
            ),
            FlagSpec::with_value(
                Some("-w"),
                Some("--workdir"),
                ArgSpec::required(
                    "dir",
                    "Working directory in container",
                    ValueSource::Freeform,
                ),
                "Path to workdir directory for this command",
            ),
            FlagSpec::with_value(
                Some("-e"),
                Some("--env"),
                ArgSpec::required("KEY=VAL", "Environment variable", ValueSource::Freeform),
                "Set environment variables",
            )
            .repeatable(),
        ],
        &[
            COMPOSE_SERVICE_REQ,
            ArgSpec::required("command", "Command to execute", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args("pull", "Pull service images", &[], &[COMPOSE_SERVICES_OPT]),
    SubcommandSpec::with_args(
        "stop",
        "Stop running services",
        &[],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "start",
        "Start existing service containers",
        &[],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::with_args(
        "rm",
        "Remove stopped service containers",
        &[
            FlagSpec::bool_flag(Some("-f"), Some("--force"), "Don't ask to confirm removal")
                .common(),
            FlagSpec::bool_flag(
                Some("-s"),
                Some("--stop"),
                "Stop containers before removing",
            ),
            FlagSpec::bool_flag(Some("-v"), Some("--volumes"), "Remove anonymous volumes"),
        ],
        &[COMPOSE_SERVICES_OPT],
    ),
    SubcommandSpec::simple(
        "config",
        "Parse, resolve, and render compose configuration",
        &[],
    ),
];

const DOCKER_NETWORK_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("ls", "List networks", &[]),
    SubcommandSpec::with_args(
        "create",
        "Create a network",
        &[],
        &[ArgSpec::required(
            "network",
            "Network name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "inspect",
        "Display detailed network info",
        &[],
        &[ArgSpec::variadic(
            "network",
            "Network name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "rm",
        "Remove networks",
        &[],
        &[ArgSpec::variadic(
            "network",
            "Network name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "prune",
        "Remove all unused networks",
        &[FlagSpec::bool_flag(
            Some("-f"),
            Some("--force"),
            "Do not prompt",
        )],
    ),
];

const DOCKER_VOLUME_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("ls", "List volumes", &[]),
    SubcommandSpec::with_args(
        "create",
        "Create a volume",
        &[],
        &[ArgSpec::optional(
            "name",
            "Volume name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "inspect",
        "Display detailed volume info",
        &[],
        &[ArgSpec::variadic(
            "volume",
            "Volume name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "rm",
        "Remove volumes",
        &[FlagSpec::bool_flag(
            Some("-f"),
            Some("--force"),
            "Force removal",
        )],
        &[ArgSpec::variadic(
            "volume",
            "Volume name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "prune",
        "Remove unused local volumes",
        &[FlagSpec::bool_flag(
            Some("-f"),
            Some("--force"),
            "Do not prompt",
        )],
    ),
];

const DOCKER_GLOBAL_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-H"),
        Some("--host"),
        ArgSpec::required("host", "Daemon socket URL", ValueSource::Freeform),
        "Daemon socket to connect to",
    ),
    FlagSpec::with_value(
        None,
        Some("--context"),
        ArgSpec::required("context", "Docker CLI context", ValueSource::Freeform),
        "Name of the context to use",
    ),
    FlagSpec::with_value(
        Some("-l"),
        Some("--log-level"),
        ArgSpec::required(
            "level",
            "Log level",
            ValueSource::Enum(DOCKER_LOG_LEVEL_ENUM),
        ),
        "Set logging level",
    ),
];

const DOCKER_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "run",
        "Create and run a new container from an image",
        &[
            FlagSpec::bool_flag(Some("-d"), Some("--detach"), "Run container in background")
                .common(),
            FlagSpec::short_only("-it", "Interactive mode with pseudo-TTY").common(),
            FlagSpec::bool_flag(Some("-i"), Some("--interactive"), "Keep STDIN open"),
            FlagSpec::bool_flag(Some("-t"), Some("--tty"), "Allocate a pseudo-TTY"),
            FlagSpec::long_only("--rm", "Automatically remove container when it exits").common(),
            FlagSpec::with_value(
                Some("-p"),
                Some("--publish"),
                ArgSpec::required(
                    "host:container",
                    "Port mapping (e.g. 8080:80)",
                    ValueSource::Freeform,
                ),
                "Publish container port(s) to host",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-v"),
                Some("--volume"),
                ArgSpec::required("src:dst", "Bind mount or volume", ValueSource::Freeform),
                "Bind mount a volume",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-e"),
                Some("--env"),
                ArgSpec::required("KEY=VAL", "Environment variable", ValueSource::Freeform),
                "Set environment variables",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--env-file"),
                ArgSpec::required("file", "Env file path", ValueSource::PATH_ANY),
                "Read environment variables from file",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--name"),
                ArgSpec::required("name", "Container name", ValueSource::Freeform),
                "Assign a name to the container",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--network"),
                ArgSpec::required("net", "Network name", ValueSource::Freeform),
                "Connect container to a network",
            ),
            FlagSpec::with_value(
                Some("-w"),
                Some("--workdir"),
                ArgSpec::required(
                    "dir",
                    "Working directory inside container",
                    ValueSource::Freeform,
                ),
                "Working directory inside the container",
            ),
            FlagSpec::with_value(
                Some("-u"),
                Some("--user"),
                ArgSpec::required("user", "Username or UID[:GID]", ValueSource::Freeform),
                "Run as specified user",
            ),
            FlagSpec::with_value(
                None,
                Some("--entrypoint"),
                ArgSpec::required("cmd", "Entrypoint binary", ValueSource::Freeform),
                "Overwrite default image ENTRYPOINT",
            ),
            FlagSpec::with_value(
                None,
                Some("--restart"),
                ArgSpec::required(
                    "policy",
                    "Restart policy",
                    ValueSource::Enum(DOCKER_RESTART_ENUM),
                ),
                "Restart policy to apply when container exits",
            ),
            FlagSpec::with_value(
                None,
                Some("--pull"),
                ArgSpec::required("policy", "Pull policy", ValueSource::Enum(DOCKER_PULL_ENUM)),
                "Pull image before running",
            ),
            FlagSpec::with_value(
                None,
                Some("--platform"),
                ArgSpec::required("os/arch", "Target platform", ValueSource::Freeform),
                "Set target platform (e.g. linux/amd64)",
            ),
        ],
        &[
            ArgSpec::required("image", "Container image name[:tag]", ValueSource::Freeform),
            ArgSpec::variadic(
                "command",
                "Command and arguments",
                false,
                ValueSource::Freeform,
            ),
        ],
    ),
    SubcommandSpec::with_args(
        "exec",
        "Execute a command in a running container",
        &[
            FlagSpec::short_only("-it", "Interactive mode with pseudo-TTY").common(),
            FlagSpec::bool_flag(Some("-i"), Some("--interactive"), "Keep STDIN open"),
            FlagSpec::bool_flag(Some("-t"), Some("--tty"), "Allocate a pseudo-TTY"),
            FlagSpec::bool_flag(Some("-d"), Some("--detach"), "Run command in background"),
            FlagSpec::with_value(
                Some("-u"),
                Some("--user"),
                ArgSpec::required("user", "Username or UID", ValueSource::Freeform),
                "Run as specified user",
            ),
            FlagSpec::with_value(
                Some("-w"),
                Some("--workdir"),
                ArgSpec::required("dir", "Working directory", ValueSource::Freeform),
                "Working directory inside container",
            ),
            FlagSpec::with_value(
                Some("-e"),
                Some("--env"),
                ArgSpec::required("KEY=VAL", "Environment variable", ValueSource::Freeform),
                "Set environment variables",
            )
            .repeatable(),
        ],
        &[
            ArgSpec::required("container", "Container name or ID", ValueSource::Freeform),
            ArgSpec::required("command", "Command to execute", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::simple(
        "ps",
        "List containers",
        &[
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Show all containers (default shows running)",
            )
            .common(),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Only display container IDs").common(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--filter"),
                ArgSpec::required(
                    "filter",
                    "Filter condition (key=val)",
                    ValueSource::Freeform,
                ),
                "Filter output based on conditions",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--format"),
                ArgSpec::required("fmt", "Go template or format", ValueSource::Freeform),
                "Format output using custom template",
            ),
        ],
    ),
    SubcommandSpec::simple(
        "images",
        "List local images",
        &[
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Show all images including intermediates",
            )
            .common(),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Only show image IDs"),
            FlagSpec::long_only("--digests", "Show image digests"),
            FlagSpec::with_value(
                Some("-f"),
                Some("--filter"),
                ArgSpec::required("filter", "Filter condition", ValueSource::Freeform),
                "Filter output",
            )
            .repeatable(),
        ],
    ),
    SubcommandSpec::with_args(
        "build",
        "Build an image from a Dockerfile",
        &[
            FlagSpec::with_value(
                Some("-t"),
                Some("--tag"),
                ArgSpec::required("name:tag", "Image name and tag", ValueSource::Freeform),
                "Name and optionally tag the built image",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-f"),
                Some("--file"),
                ArgSpec::required("dockerfile", "Path to Dockerfile", ValueSource::PATH_ANY),
                "Path to Dockerfile",
            )
            .common(),
            FlagSpec::long_only("--no-cache", "Do not use cache when building").common(),
            FlagSpec::with_value(
                None,
                Some("--build-arg"),
                ArgSpec::required("KEY=VAL", "Build-time variable", ValueSource::Freeform),
                "Set build-time variables",
            )
            .repeatable(),
            FlagSpec::with_value(
                None,
                Some("--target"),
                ArgSpec::required("stage", "Target build stage", ValueSource::Freeform),
                "Set the target build stage to build",
            ),
            FlagSpec::with_value(
                None,
                Some("--platform"),
                ArgSpec::required("os/arch", "Target platform", ValueSource::Freeform),
                "Set target platform for build",
            ),
            FlagSpec::long_only("--pull", "Always attempt to pull a newer base image"),
            FlagSpec::with_value(
                None,
                Some("--progress"),
                ArgSpec::required(
                    "type",
                    "Progress output style",
                    ValueSource::Enum(DOCKER_PROGRESS_ENUM),
                ),
                "Set type of progress output",
            ),
        ],
        &[ArgSpec::required(
            "context",
            "Build context directory",
            ValueSource::PATH_DIRS,
        )],
    ),
    SubcommandSpec::with_args(
        "pull",
        "Download an image from a registry",
        &[
            FlagSpec::bool_flag(Some("-a"), Some("--all-tags"), "Download all tagged images"),
            FlagSpec::with_value(
                None,
                Some("--platform"),
                ArgSpec::required("os/arch", "Target platform", ValueSource::Freeform),
                "Set platform if server is multi-platform",
            ),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Suppress verbose output"),
        ],
        &[ArgSpec::required(
            "image",
            "Image name[:tag]",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "push",
        "Upload an image to a registry",
        &[
            FlagSpec::bool_flag(Some("-a"), Some("--all-tags"), "Push all tags of an image"),
            FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Suppress verbose output"),
        ],
        &[ArgSpec::required(
            "image",
            "Image name[:tag]",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "logs",
        "Fetch logs of a container",
        &[
            FlagSpec::bool_flag(Some("-f"), Some("--follow"), "Follow log output").common(),
            FlagSpec::with_value(
                Some("-n"),
                Some("--tail"),
                ArgSpec::required("lines", "Number of lines from end", ValueSource::Freeform),
                "Number of lines to show from the end of logs",
            )
            .common(),
            FlagSpec::bool_flag(Some("-t"), Some("--timestamps"), "Show timestamps"),
            FlagSpec::with_value(
                None,
                Some("--since"),
                ArgSpec::required("time", "Timestamp or duration", ValueSource::Freeform),
                "Show logs since timestamp",
            ),
        ],
        &[ArgSpec::required(
            "container",
            "Container name or ID",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "stop",
        "Stop one or more running containers",
        &[FlagSpec::with_value(
            Some("-t"),
            Some("--time"),
            ArgSpec::required(
                "secs",
                "Seconds to wait before killing",
                ValueSource::Freeform,
            ),
            "Grace period before SIGKILL",
        )],
        &[ArgSpec::variadic(
            "container",
            "Container name(s) or ID(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "start",
        "Start one or more stopped containers",
        &[
            FlagSpec::bool_flag(Some("-a"), Some("--attach"), "Attach STDOUT/STDERR"),
            FlagSpec::bool_flag(Some("-i"), Some("--interactive"), "Attach container STDIN"),
        ],
        &[ArgSpec::variadic(
            "container",
            "Container name(s) or ID(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "rm",
        "Remove one or more containers",
        &[
            FlagSpec::bool_flag(
                Some("-f"),
                Some("--force"),
                "Force removal of running container",
            )
            .common(),
            FlagSpec::bool_flag(Some("-v"), Some("--volumes"), "Remove anonymous volumes"),
        ],
        &[ArgSpec::variadic(
            "container",
            "Container name(s) or ID(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "rmi",
        "Remove one or more images",
        &[FlagSpec::bool_flag(Some("-f"), Some("--force"), "Force removal of image").common()],
        &[ArgSpec::variadic(
            "image",
            "Image name(s) or ID(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_nested(
        "network",
        "Manage Docker networks",
        &[],
        DOCKER_NETWORK_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "volume",
        "Manage Docker volumes",
        &[],
        DOCKER_VOLUME_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "compose",
        "Define and run multi-container applications",
        COMPOSE_GLOBAL_FLAGS,
        COMPOSE_SUBCOMMANDS,
    ),
];

// ---------------------------------------------------------------------------
// Kubernetes (`kubectl`, `helm`)
// ---------------------------------------------------------------------------

const KUBECTL_GLOBAL_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-n"),
        Some("--namespace"),
        KUBE_NS_ARG,
        "Target Kubernetes namespace",
    )
    .common()
    .conflicts_with(&["-A", "--all-namespaces"]),
    FlagSpec::with_value(
        None,
        Some("--context"),
        KUBE_CTX_ARG,
        "Kubeconfig context to use",
    )
    .common(),
    FlagSpec::with_value(
        None,
        Some("--kubeconfig"),
        ArgSpec::required("path", "Path to kubeconfig file", ValueSource::PATH_ANY),
        "Path to kubeconfig file",
    ),
    FlagSpec::bool_flag(
        Some("-A"),
        Some("--all-namespaces"),
        "List across all namespaces",
    )
    .common()
    .conflicts_with(&["-n", "--namespace"]),
    FlagSpec::with_value(
        Some("-o"),
        Some("--output"),
        ArgSpec::required(
            "format",
            "Output format",
            ValueSource::Enum(KUBE_OUTPUT_ENUM),
        ),
        "Output format (wide, yaml, json, name, jsonpath=...)",
    )
    .common(),
    FlagSpec::with_value(
        Some("-f"),
        Some("--filename"),
        ArgSpec::required(
            "file",
            "Manifest YAML/JSON file or directory",
            ValueSource::path_with_extensions(&["yaml", "yml", "json"]),
        ),
        "Filename, directory, or URL containing resource manifests",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("-l"),
        Some("--selector"),
        ArgSpec::required(
            "selector",
            "Label selector (e.g. app=web)",
            ValueSource::Freeform,
        ),
        "Filter resources by label selector",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-w"),
        Some("--watch"),
        "Watch for changes after listing",
    ),
];

const KUBECTL_CONFIG_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "use-context",
        "Set the current-context in kubeconfig",
        &[],
        &[KUBE_CTX_ARG],
    ),
    SubcommandSpec::simple("current-context", "Display the current-context", &[]),
    SubcommandSpec::simple(
        "get-contexts",
        "Describe one or many contexts",
        &[FlagSpec::with_value(
            Some("-o"),
            Some("--output"),
            ArgSpec::required(
                "format",
                "Output format",
                ValueSource::Enum(&[EnumValue::new("name", "Print context names only")]),
            ),
            "Output format",
        )],
    ),
    SubcommandSpec::with_args(
        "set-context",
        "Set a context entry in kubeconfig",
        &[
            FlagSpec::long_only("--current", "Modify the current context").common(),
            FlagSpec::with_value(
                None,
                Some("--namespace"),
                KUBE_NS_ARG,
                "Default namespace for context",
            )
            .common(),
        ],
        &[ArgSpec::optional(
            "context",
            "Context name",
            ValueSource::Dynamic(DynamicProviderKind::KubeContexts),
        )],
    ),
    SubcommandSpec::simple(
        "view",
        "Display merged kubeconfig settings",
        &[
            FlagSpec::long_only("--minify", "Remove info not used by current-context").common(),
            FlagSpec::long_only("--flatten", "Flatten kubeconfig into self-contained output"),
        ],
    ),
];

const KUBECTL_ROLLOUT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "status",
        "Show rollout status",
        &[],
        &[ArgSpec::required(
            "resource",
            "Resource (e.g. deploy/api)",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "restart",
        "Restart a resource rollout",
        &[],
        &[ArgSpec::required(
            "resource",
            "Resource (e.g. deploy/api)",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "undo",
        "Undo a previous rollout",
        &[],
        &[ArgSpec::required(
            "resource",
            "Resource (e.g. deploy/api)",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "history",
        "View rollout revision history",
        &[],
        &[ArgSpec::required(
            "resource",
            "Resource (e.g. deploy/api)",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "pause",
        "Pause rollout",
        &[],
        &[ArgSpec::required(
            "resource",
            "Resource",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "resume",
        "Resume paused rollout",
        &[],
        &[ArgSpec::required(
            "resource",
            "Resource",
            ValueSource::Freeform,
        )],
    ),
];

const KUBECTL_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "get",
        "Display one or many Kubernetes resources",
        &[
            FlagSpec::with_value(
                Some("-o"),
                Some("--output"),
                ArgSpec::required(
                    "format",
                    "Output format",
                    ValueSource::Enum(KUBE_OUTPUT_ENUM),
                ),
                "Output format (wide, yaml, json, name, jsonpath=...)",
            )
            .common(),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common()
            .conflicts_with(&["-A", "--all-namespaces"]),
            FlagSpec::bool_flag(
                Some("-A"),
                Some("--all-namespaces"),
                "List across all namespaces",
            )
            .common()
            .conflicts_with(&["-n", "--namespace"]),
            FlagSpec::bool_flag(Some("-w"), Some("--watch"), "Watch for changes").common(),
            FlagSpec::with_value(
                Some("-l"),
                Some("--selector"),
                ArgSpec::required("selector", "Label selector", ValueSource::Freeform),
                "Filter by label selector",
            )
            .common(),
            FlagSpec::long_only("--show-labels", "Show all labels as last column"),
        ],
        &[
            ArgSpec::required(
                "resource",
                "Resource type",
                ValueSource::Enum(KUBE_RESOURCES_ENUM),
            ),
            ArgSpec::variadic("name", "Resource name(s)", false, ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "describe",
        "Show detailed state of specific resource(s)",
        &[
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-A"),
                Some("--all-namespaces"),
                "Across all namespaces",
            ),
            FlagSpec::with_value(
                Some("-l"),
                Some("--selector"),
                ArgSpec::required("selector", "Label selector", ValueSource::Freeform),
                "Filter by label selector",
            ),
        ],
        &[
            ArgSpec::required(
                "resource",
                "Resource type",
                ValueSource::Enum(KUBE_RESOURCES_ENUM),
            ),
            ArgSpec::variadic("name", "Resource name(s)", false, ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "logs",
        "Print logs for a container in a pod",
        &[
            FlagSpec::bool_flag(Some("-f"), Some("--follow"), "Stream logs continuously").common(),
            FlagSpec::with_value(
                Some("-c"),
                Some("--container"),
                ArgSpec::required("container", "Container name in pod", ValueSource::Freeform),
                "Specify container name",
            )
            .common(),
            FlagSpec::bool_flag(
                Some("-p"),
                Some("--previous"),
                "Print logs for previous container instance",
            ),
            FlagSpec::with_value(
                None,
                Some("--tail"),
                ArgSpec::required("lines", "Lines from end", ValueSource::Freeform),
                "Lines of recent log file to display",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--since"),
                ArgSpec::required(
                    "duration",
                    "Relative duration (e.g. 5m, 1h)",
                    ValueSource::Freeform,
                ),
                "Return logs newer than duration",
            ),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::long_only("--timestamps", "Include timestamps on each line"),
            FlagSpec::long_only(
                "--all-containers",
                "Get logs from all containers in the pod",
            ),
        ],
        &[ArgSpec::required(
            "pod",
            "Pod name or type/name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "exec",
        "Execute a command in a container",
        &[
            FlagSpec::short_only("-it", "Interactive shell with TTY").common(),
            FlagSpec::bool_flag(Some("-i"), Some("--stdin"), "Pass stdin to container"),
            FlagSpec::bool_flag(Some("-t"), Some("--tty"), "Stdin is a TTY"),
            FlagSpec::with_value(
                Some("-c"),
                Some("--container"),
                ArgSpec::required("container", "Container name", ValueSource::Freeform),
                "Target container name",
            ),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
        ],
        &[
            ArgSpec::required("pod", "Pod name", ValueSource::Freeform),
            ArgSpec::variadic(
                "command",
                "Command to execute",
                false,
                ValueSource::Freeform,
            ),
        ],
    ),
    SubcommandSpec::simple(
        "apply",
        "Apply a configuration to a resource by file or stdin",
        &[
            FlagSpec::with_value(
                Some("-f"),
                Some("--filename"),
                ArgSpec::required(
                    "file",
                    "Manifest file or directory",
                    ValueSource::path_with_extensions(&["yaml", "yml", "json"]),
                ),
                "Files or directories containing manifests",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-k"),
                Some("--kustomize"),
                ArgSpec::required("dir", "Kustomization directory", ValueSource::PATH_DIRS),
                "Process kustomization directory",
            ),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--dry-run"),
                ArgSpec::required("mode", "Dry-run mode", ValueSource::Enum(KUBE_DRY_RUN_ENUM)),
                "Simulate apply without persisting",
            ),
            FlagSpec::long_only(
                "--server-side",
                "Run apply in the server rather than client",
            ),
        ],
    ),
    SubcommandSpec::with_args(
        "delete",
        "Delete resources by file, name, or label selector",
        &[
            FlagSpec::with_value(
                Some("-f"),
                Some("--filename"),
                ArgSpec::required(
                    "file",
                    "Manifest file",
                    ValueSource::path_with_extensions(&["yaml", "yml", "json"]),
                ),
                "Filename containing resources to delete",
            )
            .common()
            .repeatable(),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::with_value(
                Some("-l"),
                Some("--selector"),
                ArgSpec::required("selector", "Label selector", ValueSource::Freeform),
                "Delete resources matching selector",
            ),
            FlagSpec::long_only("--force", "Immediate deletion"),
            FlagSpec::long_only("--all", "Delete all resources of specified type"),
        ],
        &[
            ArgSpec::optional(
                "resource",
                "Resource type",
                ValueSource::Enum(KUBE_RESOURCES_ENUM),
            ),
            ArgSpec::variadic("name", "Resource name(s)", false, ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "edit",
        "Edit a resource on the server in default editor",
        &[
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::with_value(
                Some("-o"),
                Some("--output"),
                ArgSpec::required(
                    "format",
                    "Edit format",
                    ValueSource::Enum(&[
                        EnumValue::new("yaml", "YAML"),
                        EnumValue::new("json", "JSON"),
                    ]),
                ),
                "Output format for editing",
            ),
        ],
        &[
            ArgSpec::required(
                "resource",
                "Resource type",
                ValueSource::Enum(KUBE_RESOURCES_ENUM),
            ),
            ArgSpec::required("name", "Resource name", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "scale",
        "Set a new size for a Deployment, ReplicaSet, or StatefulSet",
        &[
            FlagSpec::with_value(
                None,
                Some("--replicas"),
                ArgSpec::required("count", "Desired replica count", ValueSource::Freeform),
                "New desired number of replicas",
            )
            .common(),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
        ],
        &[ArgSpec::required(
            "resource/name",
            "Target workload (e.g. deploy/api)",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_nested(
        "rollout",
        "Manage deployment/daemonset rollouts",
        &[],
        KUBECTL_ROLLOUT_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "port-forward",
        "Forward local ports to a pod or service",
        &[
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--address"),
                ArgSpec::required(
                    "addr",
                    "Bind addresses (e.g. 0.0.0.0)",
                    ValueSource::Freeform,
                ),
                "Addresses to listen on",
            ),
        ],
        &[
            ArgSpec::required("target", "Pod or svc/name", ValueSource::Freeform),
            ArgSpec::required(
                "local:remote",
                "Port mapping (e.g. 8080:80)",
                ValueSource::Freeform,
            ),
        ],
    ),
    SubcommandSpec::with_nested(
        "config",
        "Modify kubeconfig files and contexts",
        &[],
        KUBECTL_CONFIG_SUBCOMMANDS,
    ),
];

const HELM_REPO_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "add",
        "Add a chart repository",
        &[],
        &[
            ArgSpec::required("name", "Repo name", ValueSource::Freeform),
            ArgSpec::required("url", "Repo URL", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::simple("update", "Update local chart repository cache", &[]),
    SubcommandSpec::simple("list", "List configured chart repositories", &[]),
    SubcommandSpec::with_args(
        "remove",
        "Remove chart repositories",
        &[],
        &[ArgSpec::variadic(
            "name",
            "Repo name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
];

const HELM_RELEASE_FLAGS: &[FlagSpec] = &[
    FlagSpec::bool_flag(
        Some("-i"),
        Some("--install"),
        "Install release if it does not exist",
    )
    .common(),
    FlagSpec::with_value(
        Some("-f"),
        Some("--values"),
        ArgSpec::required(
            "values-file",
            "Values YAML file",
            ValueSource::path_with_extensions(&["yaml", "yml"]),
        ),
        "Specify values in a YAML file",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        None,
        Some("--set"),
        ArgSpec::required("key=val", "Override chart value", ValueSource::Freeform),
        "Set values on the command line",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("-n"),
        Some("--namespace"),
        KUBE_NS_ARG,
        "Target Kubernetes namespace",
    )
    .common(),
    FlagSpec::long_only("--create-namespace", "Create release namespace if missing"),
    FlagSpec::long_only("--atomic", "Roll back changes automatically on failure"),
    FlagSpec::long_only("--wait", "Wait until all resources are ready"),
    FlagSpec::long_only("--dry-run", "Simulate installation or upgrade"),
];

const HELM_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "install",
        "Install a Helm chart",
        HELM_RELEASE_FLAGS,
        &[
            ArgSpec::required("release", "Release name", ValueSource::Freeform),
            ArgSpec::required("chart", "Chart reference or path", ValueSource::PATH_ANY),
        ],
    ),
    SubcommandSpec::with_args(
        "upgrade",
        "Upgrade a release",
        HELM_RELEASE_FLAGS,
        &[
            ArgSpec::required("release", "Release name", ValueSource::Freeform),
            ArgSpec::required("chart", "Chart reference or path", ValueSource::PATH_ANY),
        ],
    ),
    SubcommandSpec::with_args(
        "uninstall",
        "Uninstall a release",
        &[FlagSpec::with_value(
            Some("-n"),
            Some("--namespace"),
            KUBE_NS_ARG,
            "Target namespace",
        )
        .common()],
        &[ArgSpec::variadic(
            "release",
            "Release name(s)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple(
        "list",
        "List releases",
        &[
            FlagSpec::bool_flag(
                Some("-A"),
                Some("--all-namespaces"),
                "List across all namespaces",
            )
            .common(),
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
        ],
    )
    .with_aliases(&["ls"]),
    SubcommandSpec::with_args(
        "status",
        "Display status of a named release",
        &[],
        &[ArgSpec::required(
            "release",
            "Release name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "history",
        "Fetch release revision history",
        &[],
        &[ArgSpec::required(
            "release",
            "Release name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "rollback",
        "Roll back a release to a previous revision",
        &[],
        &[
            ArgSpec::required("release", "Release name", ValueSource::Freeform),
            ArgSpec::optional("revision", "Revision number", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_nested(
        "repo",
        "Add, list, remove, and update chart repositories",
        &[],
        HELM_REPO_SUBCOMMANDS,
    ),
    SubcommandSpec::with_args(
        "template",
        "Locally render chart templates",
        HELM_RELEASE_FLAGS,
        &[
            ArgSpec::required("release", "Release name", ValueSource::Freeform),
            ArgSpec::required("chart", "Chart path or ref", ValueSource::PATH_ANY),
        ],
    ),
    SubcommandSpec::with_args(
        "lint",
        "Examine a chart for possible issues",
        &[],
        &[ArgSpec::optional(
            "path",
            "Chart directory",
            ValueSource::PATH_DIRS,
        )],
    ),
];

// ---------------------------------------------------------------------------
// Terraform, AWS, GCloud, Azure
// ---------------------------------------------------------------------------

const TF_VAR_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-var"),
        None,
        ArgSpec::required(
            "key=val",
            "Input variable assignment",
            ValueSource::Freeform,
        ),
        "Set a Terraform input variable",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("-var-file"),
        None,
        ArgSpec::required(
            "file",
            "Variable definitions file",
            ValueSource::path_with_extensions(&["tfvars", "json"]),
        ),
        "Load variable values from file",
    )
    .common()
    .repeatable(),
    FlagSpec::with_value(
        Some("-target"),
        None,
        ArgSpec::required("resource", "Resource address", ValueSource::Freeform),
        "Limit operation to specific resource",
    )
    .repeatable(),
];

const TF_STATE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List resources in the state", &[]),
    SubcommandSpec::with_args(
        "show",
        "Show a resource in the state",
        &[],
        &[ArgSpec::required(
            "address",
            "Resource address",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "mv",
        "Move an item in the state",
        &[],
        &[
            ArgSpec::required("source", "Source address", ValueSource::Freeform),
            ArgSpec::required("dest", "Destination address", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "rm",
        "Remove instances from the state",
        &[],
        &[ArgSpec::variadic(
            "address",
            "Resource address(es)",
            true,
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("pull", "Pull current state and output to stdout", &[]),
    SubcommandSpec::with_args(
        "push",
        "Update remote state from local state file",
        &[],
        &[ArgSpec::required(
            "file",
            "State file",
            ValueSource::PATH_ANY,
        )],
    ),
];

const TF_WORKSPACE_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List workspaces", &[]),
    SubcommandSpec::with_args(
        "select",
        "Select a workspace",
        &[],
        &[ArgSpec::required(
            "name",
            "Workspace name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "new",
        "Create a new workspace",
        &[],
        &[ArgSpec::required(
            "name",
            "Workspace name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "delete",
        "Delete an existing workspace",
        &[],
        &[ArgSpec::required(
            "name",
            "Workspace name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("show", "Show the name of the current workspace", &[]),
];

const TERRAFORM_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "init",
        "Prepare working directory and download providers",
        &[
            FlagSpec::short_only("-upgrade", "Upgrade modules and provider plugins").common(),
            FlagSpec::short_only("-reconfigure", "Reconfigure backend ignoring saved config"),
            FlagSpec::short_only("-migrate-state", "Migrate existing state to new backend"),
            FlagSpec::with_value(
                Some("-backend-config"),
                None,
                ArgSpec::required(
                    "path",
                    "Backend config file or key=val",
                    ValueSource::PATH_ANY,
                ),
                "Provide partial backend configuration",
            )
            .repeatable(),
        ],
    ),
    SubcommandSpec::simple(
        "plan",
        "Show changes required by current configuration",
        &[
            FlagSpec::with_value(
                Some("-out"),
                None,
                ArgSpec::required("file", "Saved plan file path", ValueSource::PATH_ANY),
                "Write generated plan to file",
            )
            .common(),
            FlagSpec::short_only("-destroy", "Generate a plan to destroy all resources"),
            FlagSpec::with_value(
                Some("-var"),
                None,
                ArgSpec::required("key=val", "Input variable", ValueSource::Freeform),
                "Set an input variable",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-var-file"),
                None,
                ArgSpec::required("file", "Variables file", ValueSource::PATH_ANY),
                "Load variables from file",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-target"),
                None,
                ArgSpec::required("addr", "Resource address", ValueSource::Freeform),
                "Target specific resource",
            )
            .repeatable(),
        ],
    ),
    SubcommandSpec::with_args(
        "apply",
        "Create or update infrastructure",
        &[
            FlagSpec::short_only("-auto-approve", "Skip interactive approval of plan").common(),
            FlagSpec::with_value(
                Some("-var"),
                None,
                ArgSpec::required("key=val", "Input variable", ValueSource::Freeform),
                "Set an input variable",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-var-file"),
                None,
                ArgSpec::required("file", "Variables file", ValueSource::PATH_ANY),
                "Load variables from file",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-target"),
                None,
                ArgSpec::required("addr", "Resource address", ValueSource::Freeform),
                "Target specific resource",
            )
            .repeatable(),
        ],
        &[ArgSpec::optional(
            "plan-file",
            "Optional saved plan file",
            ValueSource::PATH_ANY,
        )],
    ),
    SubcommandSpec::simple(
        "destroy",
        "Destroy previously-created infrastructure",
        &[
            FlagSpec::short_only("-auto-approve", "Skip interactive approval").common(),
            FlagSpec::with_value(
                Some("-var"),
                None,
                ArgSpec::required("key=val", "Input variable", ValueSource::Freeform),
                "Set an input variable",
            )
            .repeatable(),
            FlagSpec::with_value(
                Some("-var-file"),
                None,
                ArgSpec::required("file", "Variables file", ValueSource::PATH_ANY),
                "Load variables from file",
            )
            .repeatable(),
        ],
    ),
    SubcommandSpec::simple(
        "fmt",
        "Reformat configuration files to canonical style",
        &[
            FlagSpec::short_only("-recursive", "Also process files in subdirectories").common(),
            FlagSpec::short_only("-check", "Check if files are formatted without writing"),
            FlagSpec::short_only("-diff", "Display diffs of formatting changes"),
        ],
    ),
    SubcommandSpec::simple(
        "validate",
        "Validate configuration syntax and consistency",
        &[FlagSpec::short_only(
            "-json",
            "Produce machine-readable JSON output",
        )],
    ),
    SubcommandSpec::with_args(
        "output",
        "Show output values from root module",
        &[
            FlagSpec::short_only("-raw", "Print raw string value without quotes").common(),
            FlagSpec::short_only("-json", "Format outputs as JSON").common(),
        ],
        &[ArgSpec::optional(
            "name",
            "Output variable name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_nested(
        "state",
        "Advanced state management",
        &[],
        TF_STATE_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "workspace",
        "Workspace management",
        &[],
        TF_WORKSPACE_SUBCOMMANDS,
    ),
    SubcommandSpec::simple(
        "refresh",
        "Update state to match remote systems",
        TF_VAR_FLAGS,
    ),
];

const AWS_S3_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "ls",
        "List S3 objects and prefixes",
        &[],
        &[ArgSpec::optional(
            "s3-uri",
            "s3://bucket/prefix",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "cp",
        "Copy files to/from S3",
        &[FlagSpec::long_only("--recursive", "Copy recursively").common()],
        &[
            ArgSpec::required("src", "Source path or s3:// URI", ValueSource::PATH_ANY),
            ArgSpec::required(
                "dst",
                "Destination path or s3:// URI",
                ValueSource::PATH_ANY,
            ),
        ],
    ),
    SubcommandSpec::with_args(
        "mv",
        "Move files to/from S3",
        &[FlagSpec::long_only("--recursive", "Move recursively")],
        &[
            ArgSpec::required("src", "Source", ValueSource::PATH_ANY),
            ArgSpec::required("dst", "Destination", ValueSource::PATH_ANY),
        ],
    ),
    SubcommandSpec::with_args(
        "rm",
        "Delete S3 objects",
        &[FlagSpec::long_only("--recursive", "Delete recursively")],
        &[ArgSpec::required(
            "s3-uri",
            "s3://bucket/key",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::with_args(
        "sync",
        "Sync directories and S3 prefixes",
        &[
            FlagSpec::long_only("--delete", "Delete files not in source").common(),
            FlagSpec::long_only("--dryrun", "Preview operations"),
        ],
        &[
            ArgSpec::required("src", "Source", ValueSource::PATH_ANY),
            ArgSpec::required("dst", "Destination", ValueSource::PATH_ANY),
        ],
    ),
];

const AWS_STS_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "get-caller-identity",
        "Return details about the active IAM identity",
        &[],
    ),
    SubcommandSpec::simple(
        "assume-role",
        "Request temporary security credentials for a role",
        &[],
    ),
];

const AWS_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_nested(
        "s3",
        "Amazon S3 high-level file commands",
        &[],
        AWS_S3_SUBCOMMANDS,
    ),
    SubcommandSpec::simple("ec2", "Amazon EC2 virtual machine operations", &[]),
    SubcommandSpec::simple("eks", "Amazon EKS Kubernetes cluster management", &[]),
    SubcommandSpec::simple("ecs", "Amazon ECS container service management", &[]),
    SubcommandSpec::simple("lambda", "AWS Lambda serverless functions", &[]),
    SubcommandSpec::simple("iam", "AWS Identity and Access Management", &[]),
    SubcommandSpec::with_nested(
        "sts",
        "AWS Security Token Service",
        &[],
        AWS_STS_SUBCOMMANDS,
    ),
    SubcommandSpec::simple("logs", "Amazon CloudWatch Logs", &[]),
    SubcommandSpec::simple(
        "ssm",
        "AWS Systems Manager (Parameter Store, Session Manager)",
        &[],
    ),
    SubcommandSpec::simple("secretsmanager", "AWS Secrets Manager", &[]),
    SubcommandSpec::simple("ecr", "Amazon Elastic Container Registry", &[]),
    SubcommandSpec::simple(
        "configure",
        "Configure AWS CLI profiles and credentials",
        &[],
    ),
];

const GCLOUD_AUTH_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("login", "Authorize gcloud to access Google Cloud", &[]),
    SubcommandSpec::simple("list", "List credentialed accounts", &[]),
    SubcommandSpec::simple("print-access-token", "Print an OAuth2 access token", &[]),
    SubcommandSpec::simple(
        "application-default",
        "Manage Application Default Credentials",
        &[],
    ),
];

const GCLOUD_CONFIG_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "set",
        "Set a gcloud configuration property",
        &[],
        &[
            ArgSpec::required(
                "property",
                "Property name (e.g. project)",
                ValueSource::Freeform,
            ),
            ArgSpec::required("value", "Property value", ValueSource::Freeform),
        ],
    ),
    SubcommandSpec::with_args(
        "get",
        "Print value of a configuration property",
        &[],
        &[ArgSpec::required(
            "property",
            "Property name",
            ValueSource::Freeform,
        )],
    ),
    SubcommandSpec::simple("list", "List all properties in active configuration", &[]),
    SubcommandSpec::simple("configurations", "Manage named gcloud configurations", &[]),
];

const GCLOUD_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_nested(
        "auth",
        "Manage oauth2 credentials for Google Cloud",
        &[],
        GCLOUD_AUTH_SUBCOMMANDS,
    ),
    SubcommandSpec::with_nested(
        "config",
        "View and edit gcloud CLI properties",
        &[],
        GCLOUD_CONFIG_SUBCOMMANDS,
    ),
    SubcommandSpec::simple(
        "compute",
        "Create and manipulate Compute Engine resources",
        &[],
    ),
    SubcommandSpec::simple("container", "Deploy and manage GKE clusters", &[]),
    SubcommandSpec::simple("run", "Manage Cloud Run services and jobs", &[]),
    SubcommandSpec::simple(
        "storage",
        "Create and manage Cloud Storage buckets and objects",
        &[],
    ),
    SubcommandSpec::simple("iam", "Manage IAM service accounts and policies", &[]),
    SubcommandSpec::simple("projects", "Create and manage project access policies", &[]),
    SubcommandSpec::simple("logging", "Read and write Cloud Logging entries", &[]),
    SubcommandSpec::simple("builds", "Create and manage Cloud Builds", &[]),
];

const AZ_ACCOUNT_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple("list", "List available Azure subscriptions", &[]),
    SubcommandSpec::with_args(
        "set",
        "Set active subscription",
        &[FlagSpec::with_value(
            Some("-s"),
            Some("--subscription"),
            ArgSpec::required("sub", "Subscription name or ID", ValueSource::Freeform),
            "Target subscription",
        )
        .common()],
        &[],
    ),
    SubcommandSpec::simple("show", "Show details of active subscription", &[]),
];

const AZ_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::simple(
        "login",
        "Log in to Azure",
        &[FlagSpec::long_only(
            "--use-device-code",
            "Use device code auth flow",
        )],
    ),
    SubcommandSpec::with_nested(
        "account",
        "Manage Azure subscription information",
        &[],
        AZ_ACCOUNT_SUBCOMMANDS,
    ),
    SubcommandSpec::simple("group", "Manage Azure resource groups", &[]),
    SubcommandSpec::simple("vm", "Manage Linux or Windows virtual machines", &[]),
    SubcommandSpec::simple("aks", "Manage Azure Kubernetes Services", &[]),
    SubcommandSpec::simple("webapp", "Manage Azure web apps", &[]),
    SubcommandSpec::simple("storage", "Manage Azure Cloud Storage resources", &[]),
    SubcommandSpec::simple("acr", "Manage Azure Container Registries", &[]),
    SubcommandSpec::simple(
        "keyvault",
        "Manage KeyVault keys, secrets, and certificates",
        &[],
    ),
    SubcommandSpec::simple("network", "Manage Azure network resources", &[]),
];

// ---------------------------------------------------------------------------
// Systemd (`systemctl`, `journalctl`), `nginx`, `crontab`
// ---------------------------------------------------------------------------

const SYSTEMCTL_GLOBAL_FLAGS: &[FlagSpec] = &[
    FlagSpec::long_only(
        "--user",
        "Connect to user service manager instead of system",
    )
    .common()
    .conflicts_with(&["--system"]),
    FlagSpec::long_only("--system", "Connect to system service manager")
        .conflicts_with(&["--user"]),
    FlagSpec::long_only(
        "--now",
        "Start or stop unit immediately when enabling/disabling",
    )
    .common(),
    FlagSpec::long_only("--failed", "Show only failed units").common(),
    FlagSpec::long_only("--no-pager", "Do not pipe output into a pager"),
    FlagSpec::bool_flag(Some("-q"), Some("--quiet"), "Suppress output"),
    FlagSpec::with_value(
        Some("-H"),
        Some("--host"),
        ArgSpec::required(
            "host",
            "Remote SSH host",
            ValueSource::Dynamic(DynamicProviderKind::SshHosts),
        ),
        "Execute operation on remote host",
    ),
];

const SYSTEMCTL_SUBCOMMANDS: &[SubcommandSpec] = &[
    SubcommandSpec::with_args(
        "start",
        "Start (activate) one or more units",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "stop",
        "Stop (deactivate) one or more units",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "restart",
        "Stop and start one or more units",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "reload",
        "Reload unit configuration without restarting",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "status",
        "Show runtime status of units",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[ArgSpec::variadic(
            "unit",
            "Systemd unit name(s)",
            false,
            ValueSource::Dynamic(DynamicProviderKind::SystemdUnits),
        )],
    ),
    SubcommandSpec::with_args(
        "enable",
        "Enable units to start at boot",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "disable",
        "Disable units from starting at boot",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "is-active",
        "Check whether units are active",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "is-enabled",
        "Check whether unit files are enabled",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "cat",
        "Show unit files and drop-in overrides",
        SYSTEMCTL_GLOBAL_FLAGS,
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::with_args(
        "edit",
        "Edit a drop-in snippet or full unit file",
        &[
            FlagSpec::long_only("--full", "Edit full copy of unit file").common(),
            FlagSpec::long_only("--user", "Edit user unit").common(),
        ],
        &[SYSTEMD_UNITS_REQ],
    ),
    SubcommandSpec::simple(
        "daemon-reload",
        "Reload systemd manager configuration",
        &[FlagSpec::long_only("--user", "Reload user systemd instance").common()],
    ),
    SubcommandSpec::simple(
        "list-units",
        "List units currently in memory",
        &[
            FlagSpec::long_only("--failed", "Show only failed units").common(),
            FlagSpec::bool_flag(
                Some("-a"),
                Some("--all"),
                "Show inactive/unloaded units too",
            ),
            FlagSpec::with_value(
                Some("-t"),
                Some("--type"),
                ArgSpec::required(
                    "type",
                    "Unit type",
                    ValueSource::Enum(SYSTEMD_UNIT_TYPE_ENUM),
                ),
                "List units of a particular type",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--state"),
                ArgSpec::required("state", "Unit state", ValueSource::Enum(SYSTEMD_STATE_ENUM)),
                "List units in a particular state",
            ),
            FlagSpec::long_only("--user", "List user units"),
        ],
    ),
    SubcommandSpec::simple(
        "list-unit-files",
        "List installed unit files and their enablement",
        SYSTEMCTL_GLOBAL_FLAGS,
    ),
    SubcommandSpec::simple(
        "list-timers",
        "List active systemd timers",
        &[
            FlagSpec::bool_flag(Some("-a"), Some("--all"), "Show inactive timers too").common(),
            FlagSpec::long_only("--user", "Show user timers"),
        ],
    ),
];

const JOURNALCTL_FLAGS: &[FlagSpec] = &[
    FlagSpec::with_value(
        Some("-u"),
        Some("--unit"),
        SYSTEMD_UNIT_REQ,
        "Show logs for specified systemd unit",
    )
    .common()
    .repeatable(),
    FlagSpec::bool_flag(
        Some("-f"),
        Some("--follow"),
        "Follow the journal in real time",
    )
    .common(),
    FlagSpec::with_value(
        Some("-n"),
        Some("--lines"),
        ArgSpec::required("count", "Number of recent entries", ValueSource::Freeform),
        "Number of journal entries to show",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-e"),
        Some("--pager-end"),
        "Immediately jump to end of journal",
    )
    .common(),
    FlagSpec::bool_flag(
        Some("-b"),
        Some("--boot"),
        "Show messages from current boot",
    )
    .common(),
    FlagSpec::with_value(
        Some("-p"),
        Some("--priority"),
        ArgSpec::required(
            "level",
            "Log priority level",
            ValueSource::Enum(JOURNALCTL_PRIORITY_ENUM),
        ),
        "Filter output by message priority",
    )
    .common(),
    FlagSpec::with_value(
        Some("-S"),
        Some("--since"),
        ArgSpec::required(
            "time",
            "Start time (e.g. '1 hour ago', 'today')",
            ValueSource::Freeform,
        ),
        "Show entries not older than specified date",
    )
    .common(),
    FlagSpec::with_value(
        Some("-U"),
        Some("--until"),
        ArgSpec::required("time", "End time", ValueSource::Freeform),
        "Show entries not newer than specified date",
    ),
    FlagSpec::long_only("--user", "Show entries from user systemd units").common(),
    FlagSpec::bool_flag(Some("-k"), Some("--dmesg"), "Show kernel messages only"),
    FlagSpec::bool_flag(
        Some("-x"),
        Some("--catalog"),
        "Augment log lines with explanatory texts",
    ),
    FlagSpec::with_value(
        Some("-o"),
        Some("--output"),
        ArgSpec::required(
            "format",
            "Output format",
            ValueSource::Enum(JOURNALCTL_OUTPUT_ENUM),
        ),
        "Change journal output format",
    ),
    FlagSpec::long_only("--no-pager", "Do not pipe output into a pager"),
    FlagSpec::long_only("--disk-usage", "Show total disk usage of journal files"),
    FlagSpec::with_value(
        None,
        Some("--vacuum-time"),
        ArgSpec::required(
            "duration",
            "Retention duration (e.g. 7d)",
            ValueSource::Freeform,
        ),
        "Remove archived journal files older than duration",
    ),
    FlagSpec::with_value(
        None,
        Some("--vacuum-size"),
        ArgSpec::required(
            "size",
            "Target max disk size (e.g. 500M)",
            ValueSource::Freeform,
        ),
        "Reduce disk usage below specified size",
    ),
];

// ---------------------------------------------------------------------------
// Exported Cloud & Ops Catalog
// ---------------------------------------------------------------------------

pub static SPECS: &[CommandSpec] = &[
    CommandSpec::new(
        "docker",
        "Container runtime, image builder, and compose CLI",
    )
    .with_flags(DOCKER_GLOBAL_FLAGS)
    .with_subcommands(DOCKER_SUBCOMMANDS),
    CommandSpec::new(
        "docker-compose",
        "Define and run multi-container Docker applications",
    )
    .with_flags(COMPOSE_GLOBAL_FLAGS)
    .with_subcommands(COMPOSE_SUBCOMMANDS),
    CommandSpec::new("podman", "Daemonless OCI container engine CLI")
        .with_flags(DOCKER_GLOBAL_FLAGS)
        .with_subcommands(DOCKER_SUBCOMMANDS),
    CommandSpec::new("kubectl", "Kubernetes cluster control CLI")
        .with_aliases(&["k"])
        .with_flags(KUBECTL_GLOBAL_FLAGS)
        .with_subcommands(KUBECTL_SUBCOMMANDS),
    CommandSpec::new("helm", "Kubernetes package manager for Helm charts")
        .with_flags(&[
            FlagSpec::with_value(
                Some("-n"),
                Some("--namespace"),
                KUBE_NS_ARG,
                "Target namespace",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--kube-context"),
                KUBE_CTX_ARG,
                "Kubeconfig context",
            ),
        ])
        .with_subcommands(HELM_SUBCOMMANDS),
    CommandSpec::new("terraform", "Infrastructure-as-code provisioning CLI")
        .with_aliases(&["tf", "tofu"])
        .with_subcommands(TERRAFORM_SUBCOMMANDS),
    CommandSpec::new("aws", "Amazon Web Services unified CLI")
        .with_flags(&[
            FlagSpec::with_value(
                None,
                Some("--profile"),
                ArgSpec::required("profile", "Named AWS profile", ValueSource::Freeform),
                "Use a specific profile from credentials file",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--region"),
                ArgSpec::required(
                    "region",
                    "AWS region (e.g. us-east-1)",
                    ValueSource::Freeform,
                ),
                "Override default AWS region",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--output"),
                ArgSpec::required(
                    "format",
                    "Output format",
                    ValueSource::Enum(AWS_OUTPUT_ENUM),
                ),
                "Formatting style for command output",
            )
            .common(),
            FlagSpec::long_only("--no-cli-pager", "Disable paging of output"),
            FlagSpec::with_value(
                None,
                Some("--endpoint-url"),
                ArgSpec::required("url", "Custom API endpoint URL", ValueSource::Freeform),
                "Override command's default service URL",
            ),
        ])
        .with_subcommands(AWS_SUBCOMMANDS),
    CommandSpec::new("gcloud", "Google Cloud Platform CLI")
        .with_flags(&[
            FlagSpec::with_value(
                None,
                Some("--project"),
                ArgSpec::required("project-id", "GCP project ID", ValueSource::Freeform),
                "Google Cloud project ID for this invocation",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--region"),
                ArgSpec::required("region", "GCP region", ValueSource::Freeform),
                "Google Cloud region",
            ),
            FlagSpec::with_value(
                None,
                Some("--zone"),
                ArgSpec::required("zone", "GCP zone", ValueSource::Freeform),
                "Google Cloud compute zone",
            ),
            FlagSpec::with_value(
                None,
                Some("--format"),
                ArgSpec::required(
                    "format",
                    "Output format",
                    ValueSource::Enum(GCLOUD_FORMAT_ENUM),
                ),
                "Set output format",
            ),
            FlagSpec::bool_flag(
                Some("-q"),
                Some("--quiet"),
                "Disable all interactive prompts",
            ),
        ])
        .with_subcommands(GCLOUD_SUBCOMMANDS),
    CommandSpec::new("az", "Microsoft Azure CLI")
        .with_flags(&[
            FlagSpec::with_value(
                None,
                Some("--subscription"),
                ArgSpec::required("sub", "Subscription name or ID", ValueSource::Freeform),
                "Name or ID of Azure subscription",
            )
            .common(),
            FlagSpec::with_value(
                Some("-g"),
                Some("--resource-group"),
                ArgSpec::required("rg", "Resource group name", ValueSource::Freeform),
                "Name of resource group",
            )
            .common(),
            FlagSpec::with_value(
                Some("-o"),
                Some("--output"),
                ArgSpec::required("format", "Output format", ValueSource::Enum(AZ_OUTPUT_ENUM)),
                "Output format",
            )
            .common(),
            FlagSpec::with_value(
                None,
                Some("--query"),
                ArgSpec::required(
                    "jmespath",
                    "JMESPath query expression",
                    ValueSource::Freeform,
                ),
                "Filter output with JMESPath",
            ),
        ])
        .with_subcommands(AZ_SUBCOMMANDS),
    CommandSpec::new(
        "systemctl",
        "Control the Linux systemd system and service manager",
    )
    .with_platform(PlatformFilter::LINUX)
    .with_flags(SYSTEMCTL_GLOBAL_FLAGS)
    .with_subcommands(SYSTEMCTL_SUBCOMMANDS),
    CommandSpec::new("journalctl", "Query and display Linux systemd journal logs")
        .with_platform(PlatformFilter::LINUX)
        .with_flags(JOURNALCTL_FLAGS),
    CommandSpec::new("nginx", "High-performance HTTP server and reverse proxy").with_flags(&[
        FlagSpec::short_only("-t", "Test configuration syntax and exit").common(),
        FlagSpec::short_only("-T", "Test configuration, dump it, and exit"),
        FlagSpec::with_value(
            Some("-s"),
            None,
            ArgSpec::required(
                "signal",
                "Master process signal",
                ValueSource::Enum(NGINX_SIGNAL_ENUM),
            ),
            "Send signal to master process (reload, stop, quit, reopen)",
        )
        .common(),
        FlagSpec::with_value(
            Some("-c"),
            None,
            ArgSpec::required("file", "Configuration file", ValueSource::PATH_ANY),
            "Use an alternate nginx.conf file",
        ),
        FlagSpec::with_value(
            Some("-p"),
            None,
            ArgSpec::required("prefix", "Prefix directory", ValueSource::PATH_DIRS),
            "Set prefix path",
        ),
        FlagSpec::short_only("-v", "Show nginx version"),
        FlagSpec::short_only("-V", "Show nginx version and configure options"),
    ]),
    CommandSpec::new("crontab", "Maintain per-user scheduled cron tables")
        .with_platform(PlatformFilter::UNIX)
        .with_flags(&[
            FlagSpec::short_only("-e", "Edit current user's crontab")
                .common()
                .conflicts_with(&["-l", "-r"]),
            FlagSpec::short_only("-l", "Display current user's crontab")
                .common()
                .conflicts_with(&["-e", "-r"]),
            FlagSpec::short_only("-r", "Remove current user's crontab")
                .conflicts_with(&["-e", "-l"]),
            FlagSpec::short_only("-i", "Prompt before removing crontab with -r"),
            FlagSpec::with_value(
                Some("-u"),
                None,
                ArgSpec::required("user", "Target username", ValueSource::Freeform),
                "Specify user whose crontab to modify",
            ),
        ]),
];
