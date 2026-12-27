//! Bilingual `en` + `zh-CN` typed translation catalog for AI Agent Mode, MCP client settings,
//! hazard badges, and the structured agent action audit log (`pawsh.ai`).

pawsh_core::define_catalog! {
    /// Typed translation keys for Agent Mode, MCP Preferences, and Audit Log (`ai.*`).
    pub catalog AiAgentKey (namespace = "ai") {
        ModeAgent => "mode.agent" {
            en: "Agent",
            zh_cn: "代理",
        },
        AgentGoalPlaceholder => "agent.goal.placeholder" {
            en: "Describe a multi-step task… (every step requires your approval)",
            zh_cn: "描述多步任务目标…（每一步都必须经你明确批准）",
        },
        AgentActionStart => "agent.action.start" {
            en: "Start",
            zh_cn: "开始",
        },
        AgentActionStop => "agent.action.stop" {
            en: "Stop",
            zh_cn: "停止",
        },
        AgentActionNewRun => "agent.action.new_run" {
            en: "New Run",
            zh_cn: "新任务",
        },
        AgentActionApprove => "agent.action.approve" {
            en: "Approve & Run",
            zh_cn: "批准并执行",
        },
        AgentActionReject => "agent.action.reject" {
            en: "Reject & Stop",
            zh_cn: "拒绝并停止",
        },
        AgentStepCounter => "agent.step_counter" (fn agent_step_counter(current, max)) {
            en: "Step {current}/{max}",
            zh_cn: "步骤 {current}/{max}",
        },
        AgentMcpToolsSummary => "agent.mcp_summary" (fn agent_mcp_summary(servers, tools)) {
            en: "{servers} MCP · {tools} tools",
            zh_cn: "{servers} 个 MCP · {tools} 个工具",
        },
        AgentMcpNone => "agent.mcp_none" {
            en: "No MCP servers",
            zh_cn: "未配置 MCP",
        },
        AgentEmptyTitle => "agent.empty.title" {
            en: "Approval-Gated Agent Mode",
            zh_cn: "人工审批代理模式",
        },
        AgentEmptyDesc => "agent.empty.desc" {
            en: "Proposes one structured step at a time (shell command, bounded file read, or MCP tool). Nothing ever runs automatically without your explicit approval.",
            zh_cn: "按步骤规划并提议终端命令、受限文件读取或 MCP 工具调用。未经你逐项明确批准，绝不自动执行任何操作。",
        },
        AgentStatusPlanning => "agent.status.planning" {
            en: "Planning next step…",
            zh_cn: "正在规划下一步…",
        },
        AgentStatusExecuting => "agent.status.executing" {
            en: "Executing approved step…",
            zh_cn: "正在执行已批准的步骤…",
        },
        AgentStatusAwaitingApproval => "agent.status.awaiting_approval" {
            en: "Awaiting Your Approval",
            zh_cn: "等待你的明确批准",
        },
        AgentStatusCompleted => "agent.status.completed" {
            en: "Agent Completed",
            zh_cn: "代理任务已完成",
        },
        AgentStatusStoppedUser => "agent.status.stopped_user" {
            en: "Agent stopped by user.",
            zh_cn: "代理已由用户停止。",
        },
        AgentStatusStoppedFailure => "agent.status.stopped_failure" (fn agent_stopped_failure(reason)) {
            en: "Agent stopped on failure: {reason}",
            zh_cn: "代理因步骤失败已立即停止：{reason}",
        },
        AgentStatusStoppedMaxSteps => "agent.status.stopped_max_steps" (fn agent_stopped_max_steps(max)) {
            en: "Agent stopped after reaching the {max}-step limit.",
            zh_cn: "代理已达到最大步数上限（{max} 步）并停止。",
        },
        AgentPlanHeading => "agent.plan.heading" {
            en: "Proposed Plan",
            zh_cn: "执行计划",
        },
        AgentStepKindCommand => "agent.step.command" {
            en: "Run Command",
            zh_cn: "执行命令",
        },
        AgentStepKindReadFile => "agent.step.read_file" {
            en: "Read File",
            zh_cn: "读取文件",
        },
        AgentStepKindMcpTool => "agent.step.mcp_tool" {
            en: "MCP Tool",
            zh_cn: "MCP 工具",
        },
        AgentStepKindComplete => "agent.step.complete" {
            en: "Complete",
            zh_cn: "完成",
        },
        HazardSafe => "agent.hazard.safe" {
            en: "Safe",
            zh_cn: "安全",
        },
        HazardCaution => "agent.hazard.caution" {
            en: "Caution",
            zh_cn: "注意",
        },
        HazardDangerous => "agent.hazard.dangerous" {
            en: "Dangerous",
            zh_cn: "危险",
        },
        HazardCritical => "agent.hazard.critical" {
            en: "Critical",
            zh_cn: "极危",
        },
        AgentRationaleLabel => "agent.rationale" {
            en: "Rationale",
            zh_cn: "操作说明",
        },
        AgentResolvedPathLabel => "agent.read_file.resolved_path" {
            en: "Resolved File Path (max 64 KiB, secrets redacted)",
            zh_cn: "解析后的文件路径（上限 64 KiB，敏感信息自动脱敏）",
        },
        AgentMcpTargetLabel => "agent.mcp.target" (fn agent_mcp_target(server, tool)) {
            en: "Server: {server} · Tool: {tool}",
            zh_cn: "服务：{server} · 工具：{tool}",
        },
        AgentMcpArgsLabel => "agent.mcp.args" {
            en: "Redacted Arguments",
            zh_cn: "脱敏后参数",
        },
        AgentEnvGuardNotice => "agent.env_guard_notice" (fn agent_env_guard_notice(env)) {
            en: "Env-isolation command guard active ({env}): review command carefully and complete double confirmation.",
            zh_cn: "环境隔离命令防护已激活（{env}）：请仔细核对命令并完成双重确认。",
        },
        AgentRemoteCommandWarning => "agent.remote_cmd_warning" {
            en: "Active tab is a remote session — local Agent execution is disabled. Use Insert to review in the remote terminal.",
            zh_cn: "当前标签为远程会话，已禁止在本地执行命令；请点击「填入命令」在远程终端确认。",
        },
        AgentTypedConfirmPrompt => "agent.typed_confirm.prompt" (fn agent_typed_confirm_prompt(phrase)) {
            en: "Type \"{phrase}\" to unlock Approve:",
            zh_cn: "输入「{phrase}」以解锁批准按钮：",
        },
        AgentCheckboxConfirm => "agent.confirm_checkbox" {
            en: "I reviewed this step and understand its impact",
            zh_cn: "我已检查该步骤并确认其影响",
        },
        AgentHistoryHeading => "agent.history.heading" {
            en: "Executed Steps",
            zh_cn: "已执行步骤",
        },
        AgentExitCodeBadge => "agent.exit_code" (fn agent_exit_code(code)) {
            en: "exit {code}",
            zh_cn: "退出 {code}",
        },
        AgentErrorEmptyGoal => "agent.error.empty_goal" {
            en: "Enter a goal before starting Agent Mode.",
            zh_cn: "请先输入任务目标，再启动代理模式。",
        },
        AgentErrorApprovalIncomplete => "agent.error.approval_incomplete" {
            en: "Complete all required confirmations before approving this step.",
            zh_cn: "请先完成所有必需的安全确认项，再批准该步骤。",
        },
        // Audit log UI
        AuditHeading => "audit.heading" {
            en: "Agent Audit Log",
            zh_cn: "代理操作审计日志",
        },
        AuditEmpty => "audit.empty" {
            en: "No agent actions recorded yet.",
            zh_cn: "暂无代理操作审计记录。",
        },
        AuditActionOpen => "audit.action.open" {
            en: "Open audit log",
            zh_cn: "打开审计日志",
        },
        AuditActionClear => "audit.action.clear" {
            en: "Clear",
            zh_cn: "清空",
        },
        AuditActionRefresh => "audit.action.refresh" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        AuditDecisionApproved => "audit.decision.approved" {
            en: "Approved",
            zh_cn: "已批准",
        },
        AuditDecisionRejected => "audit.decision.rejected" {
            en: "Rejected",
            zh_cn: "已拒绝",
        },
        AuditDecisionCancelled => "audit.decision.cancelled" {
            en: "Cancelled",
            zh_cn: "已取消",
        },
        AuditDecisionTimedOut => "audit.decision.timed_out" {
            en: "Timed Out",
            zh_cn: "已超时",
        },
        AuditDecisionBlocked => "audit.decision.blocked" {
            en: "Blocked",
            zh_cn: "已阻止",
        },
        AuditClearedFeedback => "audit.feedback.cleared" {
            en: "Agent audit log cleared.",
            zh_cn: "已清空代理审计日志。",
        },
        AuditOpenedFeedback => "audit.feedback.opened" {
            en: "Opened agent audit log.",
            zh_cn: "已打开代理审计日志。",
        },
        // Preferences -> AI -> Agent & MCP Servers
        SectionAgent => "settings.section.agent" {
            en: "Agent Mode",
            zh_cn: "代理模式",
        },
        FieldMaxAgentSteps => "settings.agent.max_steps.label" {
            en: "Max Agent Steps per Run",
            zh_cn: "单次代理运行最大步数",
        },
        DescMaxAgentSteps => "settings.agent.max_steps.desc" {
            en: "Hard cap on approved steps per run (1–30, default 10). Runs also stop immediately on any failure or rejection.",
            zh_cn: "单次代理任务允许的最大步数（1–30，默认 10）；遇到任何失败或拒绝也会立即停止。",
        },
        SectionMcp => "settings.section.mcp" {
            en: "MCP Servers",
            zh_cn: "MCP 工具服务",
        },
        McpOverview => "settings.mcp.overview" {
            en: "Connect local stdio or remote Streamable HTTP MCP servers. Every tool defaults to Ask (explicit per-step approval) or can be set to Deny. Auth tokens live exclusively in OS Keychain.",
            zh_cn: "连接本地 stdio 或远程 Streamable HTTP MCP 服务。所有工具默认需逐次询问批准（Ask），也可设为禁止（Deny）。认证令牌仅保存在系统凭据库中。",
        },
        McpTransportStdio => "mcp.transport.stdio" {
            en: "Stdio",
            zh_cn: "Stdio 本地进程",
        },
        McpTransportHttp => "mcp.transport.http" {
            en: "Streamable HTTP",
            zh_cn: "Streamable HTTP",
        },
        McpFieldName => "mcp.field.name" {
            en: "Server Name",
            zh_cn: "服务名称",
        },
        McpPlaceholderName => "mcp.placeholder.name" {
            en: "e.g. filesystem, github, pawsh",
            zh_cn: "例如：filesystem、github、pawsh",
        },
        McpFieldCommand => "mcp.field.command" {
            en: "Executable Command",
            zh_cn: "可执行命令",
        },
        McpPlaceholderCommand => "mcp.placeholder.command" {
            en: "e.g. npx, uvx, pawsh",
            zh_cn: "例如：npx、uvx、pawsh",
        },
        McpFieldArgs => "mcp.field.args" {
            en: "Arguments",
            zh_cn: "命令参数",
        },
        McpPlaceholderArgs => "mcp.placeholder.args" {
            en: "e.g. mcp or -y @modelcontextprotocol/server-git",
            zh_cn: "例如：mcp 或 -y @modelcontextprotocol/server-git",
        },
        McpFieldEnv => "mcp.field.env" {
            en: "Non-Secret Env Vars (KEY=VAL, ...)",
            zh_cn: "非敏感环境变量（KEY=VAL, ...）",
        },
        McpPlaceholderEnv => "mcp.placeholder.env" {
            en: "e.g. LOG_LEVEL=info, NO_COLOR=1",
            zh_cn: "例如：LOG_LEVEL=info, NO_COLOR=1",
        },
        McpFieldUrl => "mcp.field.url" {
            en: "Endpoint URL",
            zh_cn: "服务端点 URL",
        },
        McpPlaceholderUrl => "mcp.placeholder.url" {
            en: "https://mcp.example.com/mcp",
            zh_cn: "https://mcp.example.com/mcp",
        },
        McpFieldAuthHeader => "mcp.field.auth_header" {
            en: "Auth Header Name",
            zh_cn: "认证请求头名称",
        },
        McpFieldAuthToken => "mcp.field.auth_token" {
            en: "Auth Token (OS Keychain Only)",
            zh_cn: "认证令牌（仅存系统凭据库）",
        },
        McpPlaceholderAuthToken => "mcp.placeholder.auth_token" {
            en: "Optional bearer/header token (never saved to config.toml)",
            zh_cn: "可选 Bearer/Header 令牌（绝不写入 config.toml）",
        },
        McpActionAddServer => "mcp.action.add" {
            en: "Add Server",
            zh_cn: "添加服务",
        },
        McpActionSaveServer => "mcp.action.save" {
            en: "Save Server",
            zh_cn: "保存服务",
        },
        McpActionCancelEdit => "mcp.action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        McpActionTestRefresh => "mcp.action.test_refresh" {
            en: "Test / Refresh Tools",
            zh_cn: "测试并刷新工具",
        },
        McpStatusTesting => "mcp.status.testing" {
            en: "Refreshing…",
            zh_cn: "刷新中…",
        },
        McpActionEdit => "mcp.action.edit" {
            en: "Edit MCP server",
            zh_cn: "编辑 MCP 服务",
        },
        McpActionDelete => "mcp.action.delete" {
            en: "Remove MCP server",
            zh_cn: "移除 MCP 服务",
        },
        McpActionClearSecret => "mcp.action.clear_secret" {
            en: "Clear Auth Token",
            zh_cn: "清除认证令牌",
        },
        McpPolicyAsk => "mcp.policy.ask" {
            en: "Ask",
            zh_cn: "每次询问",
        },
        McpPolicyDeny => "mcp.policy.deny" {
            en: "Deny",
            zh_cn: "禁止",
        },
        McpBadgeEnabled => "mcp.badge.enabled" {
            en: "Enabled",
            zh_cn: "已启用",
        },
        McpBadgeDisabled => "mcp.badge.disabled" {
            en: "Disabled",
            zh_cn: "已停用",
        },
        McpBadgeAuthStored => "mcp.badge.auth_stored" {
            en: "Keychain Token",
            zh_cn: "已存凭据库令牌",
        },
        McpEmptyServers => "mcp.empty.servers" {
            en: "No MCP servers configured yet.",
            zh_cn: "尚未配置任何 MCP 工具服务。",
        },
        McpToolsDiscovered => "mcp.tools.discovered" (fn mcp_tools_discovered(count)) {
            en: "{count} tools discovered — configure per-tool Ask / Deny policy:",
            zh_cn: "已发现 {count} 个工具 — 可单独配置「每次询问」或「禁止」：",
        },
        McpFeedbackSaved => "mcp.feedback.saved" (fn mcp_feedback_saved(name)) {
            en: "Saved MCP server '{name}'.",
            zh_cn: "已保存 MCP 服务「{name}」。",
        },
        McpFeedbackRemoved => "mcp.feedback.removed" (fn mcp_feedback_removed(name)) {
            en: "Removed MCP server '{name}'.",
            zh_cn: "已移除 MCP 服务「{name}」。",
        },
        McpFeedbackRefreshed => "mcp.feedback.refreshed" (fn mcp_feedback_refreshed(name, count)) {
            en: "Connected to '{name}': discovered {count} tools.",
            zh_cn: "已连接「{name}」：发现 {count} 个工具。",
        },
        McpFeedbackSecretCleared => "mcp.feedback.secret_cleared" {
            en: "MCP auth token cleared from OS Keychain.",
            zh_cn: "已从系统凭据库清除 MCP 认证令牌。",
        },
        // Localized Agent approval & MCP editor validation errors
        AgentErrExplicitApproval => "agent.err.explicit_approval" {
            en: "Explicit user approval is required before executing any agent step.",
            zh_cn: "执行任何代理步骤前都必须获得你的明确批准。",
        },
        AgentErrElevatedConfirm => "agent.err.elevated_confirm" {
            en: "Check the review confirmation box before approving this elevated or critical command.",
            zh_cn: "批准高风险或极危命令前，请先勾选风险复核确认框。",
        },
        AgentErrTypedConfirm => "agent.err.typed_confirm" (fn agent_err_typed_confirm(expected)) {
            en: "Type \"{expected}\" to confirm running this command in a protected environment.",
            zh_cn: "请先输入「{expected}」以确认在受保护环境中执行该命令。",
        },
        AgentErrRemoteLocalExec => "agent.err.remote_local_exec" {
            en: "Local command execution is disabled while the active tab is a remote session.",
            zh_cn: "当前标签为远程会话，已禁止在本地执行命令。",
        },
        AgentErrMcpToolDenied => "agent.err.mcp_tool_denied" (fn agent_err_mcp_tool_denied(tool, server)) {
            en: "MCP tool '{tool}' on server '{server}' is blocked by Deny policy.",
            zh_cn: "MCP 服务「{server}」的工具「{tool}」已被禁止策略拦截。",
        },
        AgentErrNoPendingStep => "agent.err.no_pending_step" {
            en: "No pending agent step is awaiting approval.",
            zh_cn: "当前没有等待批准的代理步骤。",
        },
        McpErrEmptyName => "mcp.err.empty_name" {
            en: "MCP server name cannot be empty.",
            zh_cn: "MCP 服务名称不能为空。",
        },
        McpErrEmptyCommand => "mcp.err.empty_command" {
            en: "Executable command cannot be empty for stdio MCP servers.",
            zh_cn: "Stdio 本地 MCP 服务的可执行命令不能为空。",
        },
        McpErrCommandControlChars => "mcp.err.cmd_control_chars" {
            en: "Executable command must not contain control characters.",
            zh_cn: "可执行命令不能包含控制字符。",
        },
        McpErrInvalidUrl => "mcp.err.invalid_url" (fn mcp_err_invalid_url(detail)) {
            en: "Invalid MCP endpoint URL: {detail}",
            zh_cn: "MCP 服务端点 URL 无效：{detail}",
        },
        McpErrMaxServers => "mcp.err.max_servers" (fn mcp_err_max_servers(max)) {
            en: "Maximum of {max} MCP servers reached.",
            zh_cn: "已达到最多 {max} 个 MCP 服务的上限。",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_i18n_catalog_has_strict_en_zh_cn_parity() {
        pawsh_core::assert_catalog_valid!(AiAgentKey);
    }
}
