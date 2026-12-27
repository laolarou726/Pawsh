//! Bilingual `en` + `zh-CN` typed translation catalog for `pawsh.ai`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `ai.*` namespace.
    pub catalog AiKey (namespace = "ai") {
        TabLabel => "tab.label" {
            en: "AI Assistant",
            zh_cn: "AI 助手",
        },
        SettingsTitle => "settings.title" {
            en: "AI Assistant",
            zh_cn: "AI 助手",
        },
        SettingsQuickTip => "settings.quick_tip" (fn settings_quick_tip(shortcut)) {
            en: "Press {shortcut} or click ✨ in the top bar anytime to open AI beside your terminal.",
            zh_cn: "随时按 {shortcut} 或点击顶部栏 ✨ 图标，在终端侧边打开 AI 助手。",
        },
        HintOpenAiCompatUrl => "hint.openai_compat_url" {
            en: "Examples: https://api.deepseek.com/v1, https://openrouter.ai/api/v1",
            zh_cn: "示例：https://api.deepseek.com/v1、https://api.siliconflow.cn/v1",
        },
        SectionProvider => "section.provider" {
            en: "Provider",
            zh_cn: "模型服务商",
        },
        SectionCredentials => "section.credentials" {
            en: "Credentials",
            zh_cn: "凭据",
        },
        SectionContext => "section.context" {
            en: "Context & Safety",
            zh_cn: "上下文与安全",
        },
        SectionRedaction => "section.redaction" {
            en: "Secret Redaction",
            zh_cn: "敏感信息脱敏",
        },
        RedactionOverview => "redaction.overview" {
            en: "Built-in rules automatically scrub AWS keys, JWTs, passwords, PEM private keys, GitHub/Slack/API tokens, auth headers, and database credentials before any AI request.",
            zh_cn: "在发送任何 AI 请求前，内置规则会自动脱敏 AWS 密钥、JWT、密码、PEM 私钥、GitHub/Slack/API 令牌、认证头及数据库连接凭据。",
        },
        FieldRedactionDenylist => "redaction.denylist.label" {
            en: "Additional Redaction Patterns (Denylist Regex)",
            zh_cn: "附加脱敏规则（黑名单正则）",
        },
        DescRedactionDenylist => "redaction.denylist.desc" {
            en: "Extra regular expressions whose matches are replaced with [REDACTED].",
            zh_cn: "附加的正则表达式，匹配到的内容将被替换为 [REDACTED]。",
        },
        PlaceholderRedactionDenylist => "redaction.denylist.placeholder" {
            en: "e.g. CORP_TOKEN_[A-Z0-9]+",
            zh_cn: "例如：CORP_TOKEN_[A-Z0-9]+",
        },
        EmptyRedactionDenylist => "redaction.denylist.empty" {
            en: "No custom denylist patterns configured.",
            zh_cn: "暂未配置自定义脱敏规则。",
        },
        FieldRedactionAllowlist => "redaction.allowlist.label" {
            en: "Exempted Patterns (Allowlist Regex)",
            zh_cn: "豁免规则（白名单正则）",
        },
        DescRedactionAllowlist => "redaction.allowlist.desc" {
            en: "Regular expressions for safe strings that should skip redaction.",
            zh_cn: "用于放行已知安全的误报内容，匹配范围内的文本将跳过脱敏。",
        },
        PlaceholderRedactionAllowlist => "redaction.allowlist.placeholder" {
            en: "e.g. AKIAIOSFODNN7EXAMPLE",
            zh_cn: "例如：AKIAIOSFODNN7EXAMPLE",
        },
        EmptyRedactionAllowlist => "redaction.allowlist.empty" {
            en: "No allowlist exemptions configured.",
            zh_cn: "暂未配置脱敏白名单。",
        },
        ActionAddPattern => "redaction.action.add" {
            en: "Add",
            zh_cn: "添加",
        },
        ActionRemovePattern => "redaction.action.remove" {
            en: "Remove pattern",
            zh_cn: "移除规则",
        },
        RedactionInvalidRegex => "redaction.error.invalid_regex" (fn redaction_invalid_regex(error)) {
            en: "Invalid regex: {error}",
            zh_cn: "正则表达式无效：{error}",
        },
        RedactionEmptyRegex => "redaction.error.empty_regex" {
            en: "Enter a regular expression pattern first.",
            zh_cn: "请先输入正则表达式。",
        },
        RedactedCountOne => "redaction.count_one" {
            en: "1 secret redacted",
            zh_cn: "已脱敏 1 处敏感信息",
        },
        RedactedCountMany => "redaction.count_many" (fn redacted_count_many(count)) {
            en: "{count} secrets redacted",
            zh_cn: "已脱敏 {count} 处敏感信息",
        },
        RedactedNone => "redaction.none" {
            en: "No secrets detected",
            zh_cn: "未检测到敏感信息",
        },
        PayloadPreviewTitle => "redaction.preview_title" {
            en: "Preview what will be sent",
            zh_cn: "预览即将发送的内容",
        },
        PayloadPreviewNote => "redaction.preview_note" {
            en: "Exact redacted payload that will be sent to the AI provider:",
            zh_cn: "以下为脱敏后将发送给 AI 服务商的完整内容：",
        },
        PayloadPreviewCustomize => "redaction.preview_customize" {
            en: "Edit rules",
            zh_cn: "编辑规则",
        },
        RedactionCatPem => "redaction.cat.pem" {
            en: "PEM Key",
            zh_cn: "PEM 私钥",
        },
        RedactionCatAws => "redaction.cat.aws" {
            en: "AWS Key",
            zh_cn: "AWS 密钥",
        },
        RedactionCatGitHub => "redaction.cat.github" {
            en: "GitHub Token",
            zh_cn: "GitHub 令牌",
        },
        RedactionCatGitLab => "redaction.cat.gitlab" {
            en: "GitLab Token",
            zh_cn: "GitLab 令牌",
        },
        RedactionCatSlack => "redaction.cat.slack" {
            en: "Slack Token",
            zh_cn: "Slack 令牌",
        },
        RedactionCatApiKey => "redaction.cat.api_key" {
            en: "API Key",
            zh_cn: "API 密钥",
        },
        RedactionCatHttpAuth => "redaction.cat.http_auth" {
            en: "Auth Header",
            zh_cn: "认证头",
        },
        RedactionCatJwt => "redaction.cat.jwt" {
            en: "JWT",
            zh_cn: "JWT",
        },
        RedactionCatConnStr => "redaction.cat.conn_str" {
            en: "DB Credentials",
            zh_cn: "连接凭据",
        },
        RedactionCatGeneric => "redaction.cat.generic" {
            en: "Secret Field",
            zh_cn: "敏感字段",
        },
        RedactionCatCustom => "redaction.cat.custom" {
            en: "Custom Rule",
            zh_cn: "自定义规则",
        },
        ProviderOpenAi => "provider.openai" {
            en: "OpenAI",
            zh_cn: "OpenAI",
        },
        ProviderAnthropic => "provider.anthropic" {
            en: "Anthropic",
            zh_cn: "Anthropic",
        },
        ProviderGemini => "provider.gemini" {
            en: "Google Gemini",
            zh_cn: "Google Gemini",
        },
        ProviderOpenAiCompatible => "provider.openai_compatible" {
            en: "OpenAI-Compatible",
            zh_cn: "OpenAI 兼容接口",
        },
        ProviderOllama => "provider.ollama" {
            en: "Local Ollama",
            zh_cn: "本地 Ollama",
        },
        FieldModel => "field.model" {
            en: "Model",
            zh_cn: "模型",
        },
        FieldBaseUrl => "field.base_url" {
            en: "Base URL",
            zh_cn: "接口地址",
        },
        FieldApiKey => "field.api_key" {
            en: "API Key",
            zh_cn: "API 密钥",
        },
        PlaceholderModel => "placeholder.model" {
            en: "gpt-4o-mini, deepseek-chat, claude-sonnet-4",
            zh_cn: "gpt-4o-mini、deepseek-chat、claude-sonnet-4",
        },
        PlaceholderBaseUrl => "placeholder.base_url" {
            en: "https://api.openai.com/v1",
            zh_cn: "https://api.openai.com/v1",
        },
        PlaceholderApiKey => "placeholder.api_key" {
            en: "API key",
            zh_cn: "API 密钥",
        },
        KeychainStored => "keychain.stored" {
            en: "API key saved",
            zh_cn: "密钥已保存",
        },
        KeychainMissing => "keychain.missing" {
            en: "No API key stored",
            zh_cn: "尚未保存 API 密钥",
        },
        KeychainNotRequired => "keychain.not_required" {
            en: "No API key required",
            zh_cn: "无需 API 密钥",
        },
        KeychainBackend => "keychain.backend" (fn keychain_backend(backend)) {
            en: "Vault: {backend}",
            zh_cn: "凭据库：{backend}",
        },
        ActionSetKey => "action.set_key" {
            en: "Set Key",
            zh_cn: "保存密钥",
        },
        ActionTestKey => "action.test_key" {
            en: "Test Connection",
            zh_cn: "测试连接",
        },
        ActionClearKey => "action.clear_key" {
            en: "Clear Key",
            zh_cn: "清除密钥",
        },
        ActionOpenAssistant => "action.open_assistant" {
            en: "Open AI Assistant",
            zh_cn: "打开 AI 助手",
        },
        ActionConfigureAi => "action.configure_ai" {
            en: "Configure AI",
            zh_cn: "前往配置",
        },
        ActionGenerate => "action.generate" {
            en: "Generate",
            zh_cn: "生成",
        },
        ActionExplainFix => "action.explain_fix" {
            en: "Explain & Fix",
            zh_cn: "诊断并修复",
        },
        ActionSummarize => "action.summarize" {
            en: "Summarize",
            zh_cn: "总结",
        },
        ActionStop => "action.stop" {
            en: "Stop",
            zh_cn: "停止",
        },
        ActionInsertPrompt => "action.insert_prompt" {
            en: "Insert",
            zh_cn: "填入命令",
        },
        ActionCopy => "action.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        ActionRunArm => "action.run_arm" {
            en: "Run",
            zh_cn: "执行",
        },
        ActionRunConfirm => "action.run_confirm" {
            en: "Confirm Run",
            zh_cn: "确认执行",
        },
        ActionCancel => "action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ActionClose => "action.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        ActionResetDefaults => "action.reset_defaults" {
            en: "Reset to Defaults",
            zh_cn: "恢复默认设置",
        },
        ActionSwitchToGenerate => "action.switch_to_generate" {
            en: "Generate a command",
            zh_cn: "去生成命令",
        },
        TooltipToggleAssistant => "tooltip.toggle_assistant" {
            en: "Toggle AI Assistant",
            zh_cn: "打开/收起 AI 助手",
        },
        TooltipOpenSettings => "tooltip.open_settings" {
            en: "AI Assistant Settings",
            zh_cn: "AI 助手设置",
        },
        TooltipInsertPrompt => "tooltip.insert_prompt" {
            en: "Insert into active terminal prompt without pressing Enter",
            zh_cn: "填入当前终端命令行（不按回车，可继续编辑）",
        },
        TooltipRunCommand => "tooltip.run_command" {
            en: "Requires a second confirmation click before running",
            zh_cn: "需要二次确认后才会发送到终端执行",
        },
        TooltipStopStreaming => "tooltip.stop_streaming" {
            en: "Stop streaming response (Esc)",
            zh_cn: "停止流式生成 (Esc)",
        },
        ToggleAllowHttp => "toggle.allow_http" {
            en: "Allow insecure HTTP",
            zh_cn: "允许不安全的 HTTP",
        },
        ToggleAllowHttpDesc => "toggle.allow_http_desc" {
            en: "localhost is always allowed",
            zh_cn: "始终允许 localhost",
        },
        ToggleOsVerify => "toggle.os_verify" {
            en: "Require biometric verification",
            zh_cn: "读取密钥时要求系统验证",
        },
        ToggleOsVerifyDesc => "toggle.os_verify_desc" {
            en: "Windows Hello / Touch ID",
            zh_cn: "Windows Hello / Touch ID",
        },
        ToggleIncludeCwd => "toggle.include_cwd" {
            en: "Include working directory",
            zh_cn: "附带当前工作目录",
        },
        ToggleFailedBadge => "toggle.failed_badge" {
            en: "Show fix action on failed commands",
            zh_cn: "命令失败时显示修复按钮",
        },
        OverlayTitle => "overlay.title" {
            en: "AI Terminal Assistant",
            zh_cn: "AI 终端助手",
        },
        DrawerTitle => "drawer.title" {
            en: "AI Assistant",
            zh_cn: "AI 助手",
        },
        SetupRequiredTitle => "setup.required_title" {
            en: "API key not configured",
            zh_cn: "尚未配置 API 密钥",
        },
        SetupRequiredBody => "setup.required_body" {
            en: "Add your provider API key in Preferences to start generating commands.",
            zh_cn: "请先在偏好设置中填写并保存 API 密钥，即可生成并填入命令。",
        },
        GuideGenerate => "guide.generate" {
            en: "Describe what you want and press Enter. Review the preview, then click Insert to fill your terminal prompt safely.",
            zh_cn: "描述你想执行的操作并按 Enter 生成；结果仅作预览，点击「填入命令」即可安全填充到当前终端，绝不自动执行。",
        },
        GuideExplain => "guide.explain" {
            en: "When a command exits with a non-zero code in your terminal, it appears here automatically for one-click diagnosis and a preview-only fix.",
            zh_cn: "当终端中命令以非零退出码失败时，这里会自动捕获命令与输出，支持一键分析原因并给出可填入的修复命令。",
        },
        GuideSummarize => "guide.summarize" {
            en: "Click Summarize to analyze recent output from the active terminal automatically, or paste any logs above.",
            zh_cn: "直接点击「总结」可自动分析当前终端的最近输出，也可以在上方粘贴任意日志。",
        },
        CapturedLinesHint => "guide.captured_lines" (fn captured_lines_hint(count)) {
            en: "{count} recent terminal lines ready to summarize",
            zh_cn: "已捕获当前终端最近 {count} 行输出，可直接总结",
        },
        QuickExamplesHeading => "examples.heading" {
            en: "Try an example",
            zh_cn: "快速示例（点击即试）",
        },
        ExamplePort => "examples.port" {
            en: "Find which process is using port 8080",
            zh_cn: "查看占用 8080 端口的进程",
        },
        ExampleRecentFiles => "examples.recent_files" {
            en: "Find files modified in the last 24 hours",
            zh_cn: "查找当前目录最近 24 小时修改的文件",
        },
        ExampleDiskUsage => "examples.disk_usage" {
            en: "Show folder disk usage sorted by size",
            zh_cn: "统计各子目录磁盘占用并按大小排序",
        },
        ExampleGitLog => "examples.git_log" {
            en: "Show last 10 git commits in one line",
            zh_cn: "查看最近 10 条简洁 Git 提交记录",
        },
        ModeGenerate => "mode.generate" {
            en: "Generate",
            zh_cn: "生成命令",
        },
        ModeExplain => "mode.explain" {
            en: "Explain & Fix",
            zh_cn: "诊断修复",
        },
        ModeSummarize => "mode.summarize" {
            en: "Summarize",
            zh_cn: "总结输出",
        },
        PlaceholderPrompt => "placeholder.prompt" {
            en: "Describe the command you need… (Enter to generate)",
            zh_cn: "描述你需要的命令…（按 Enter 生成）",
        },
        PlaceholderOutput => "placeholder.output" {
            en: "Paste logs, or leave blank for recent terminal output…",
            zh_cn: "粘贴日志，或留空总结当前终端最近输出…",
        },
        ContextShell => "context.shell" (fn context_shell(shell)) {
            en: "Shell: {shell}",
            zh_cn: "Shell：{shell}",
        },
        ContextOs => "context.os" (fn context_os(os)) {
            en: "OS: {os}",
            zh_cn: "系统：{os}",
        },
        ContextCwd => "context.cwd" (fn context_cwd(cwd)) {
            en: "CWD: {cwd}",
            zh_cn: "目录：{cwd}",
        },
        ContextEnv => "context.env" (fn context_env(env)) {
            en: "Env: {env}",
            zh_cn: "环境：{env}",
        },
        StatusIdle => "status.idle" {
            en: "Ready",
            zh_cn: "就绪",
        },
        StatusBusy => "status.busy" {
            en: "Thinking…",
            zh_cn: "生成中…",
        },
        StatusTesting => "status.testing" {
            en: "Testing…",
            zh_cn: "测试中…",
        },
        StatusStreaming => "status.streaming" {
            en: "Streaming…",
            zh_cn: "流式生成中…",
        },
        StatusStopped => "status.stopped" {
            en: "Stopped",
            zh_cn: "已停止",
        },
        StatusWaitingTokens => "status.waiting_tokens" {
            en: "Waiting for response…",
            zh_cn: "等待模型响应…",
        },
        StatusStoppedEmpty => "status.stopped_empty" {
            en: "Generation stopped before any output arrived.",
            zh_cn: "已在收到输出前停止生成。",
        },
        StreamLiveHeading => "stream.live_heading" {
            en: "Live Response",
            zh_cn: "实时响应",
        },
        StreamPartialHeading => "stream.partial_heading" {
            en: "Partial Response",
            zh_cn: "部分响应",
        },
        ReasoningTitle => "reasoning.title" {
            en: "Reasoning",
            zh_cn: "思考过程",
        },
        ReasoningThinkingTitle => "reasoning.thinking_title" {
            en: "Thinking…",
            zh_cn: "正在思考…",
        },
        ReasoningChars => "reasoning.chars" (fn reasoning_chars(count)) {
            en: "{count} chars",
            zh_cn: "{count} 字符",
        },
        PreviewHeading => "preview.heading" {
            en: "Proposed Command",
            zh_cn: "建议命令",
        },
        PreviewExplanation => "preview.explanation" {
            en: "Explanation",
            zh_cn: "命令说明",
        },
        PreviewDiagnosis => "preview.diagnosis" {
            en: "Diagnosis",
            zh_cn: "原因分析",
        },
        PreviewRiskWarnings => "preview.risk_warnings" {
            en: "Safety Warnings",
            zh_cn: "安全风险提示",
        },
        PreviewConfirmRunPrompt => "preview.confirm_run_prompt" {
            en: "Confirm executing this command in the active terminal?",
            zh_cn: "确认在当前活动终端中执行此命令吗？",
        },
        SafetyProdTitle => "safety.prod_title" {
            en: "Production Session",
            zh_cn: "生产环境",
        },
        SafetyProdBody => "safety.prod_body" {
            en: "Review carefully before running.",
            zh_cn: "运行前请仔细检查。",
        },
        SafetyStagingTitle => "safety.staging_title" {
            en: "Staging Session",
            zh_cn: "预发布环境",
        },
        SafetyStagingBody => "safety.staging_body" {
            en: "Confirm before running.",
            zh_cn: "运行前请确认。",
        },
        SafetyConfirmElevated => "safety.confirm_elevated" {
            en: "I reviewed this command",
            zh_cn: "我已检查该命令并确认继续",
        },
        FailedBadge => "failed.badge" (fn failed_badge(code)) {
            en: "Exit {code} · Explain & Fix",
            zh_cn: "退出码 {code} · 诊断修复",
        },
        FailedLastCommand => "failed.last_command" (fn failed_last_command(code, cmd)) {
            en: "Failed command (exit {code}): {cmd}",
            zh_cn: "失败命令（退出码 {code}）：{cmd}",
        },
        FailedNone => "failed.none" {
            en: "No failed commands in this session.",
            zh_cn: "当前会话暂无失败命令。",
        },
        SummaryHeading => "summary.heading" {
            en: "Output Summary",
            zh_cn: "输出摘要",
        },
        SummaryRootCauses => "summary.root_causes" {
            en: "Error Root Causes",
            zh_cn: "错误根因",
        },
        SummaryMetrics => "summary.metrics" {
            en: "Key Metrics",
            zh_cn: "关键指标",
        },
        SummaryNextSteps => "summary.next_steps" {
            en: "Recommended Next Steps",
            zh_cn: "建议后续步骤",
        },
        FeedbackKeySaved => "feedback.key_saved" {
            en: "API key saved.",
            zh_cn: "API 密钥已保存。",
        },
        FeedbackKeyCleared => "feedback.key_cleared" {
            en: "API key removed.",
            zh_cn: "API 密钥已移除。",
        },
        FeedbackCopied => "feedback.copied" {
            en: "Command copied to clipboard.",
            zh_cn: "命令已复制到剪贴板。",
        },
        FeedbackInserted => "feedback.inserted" {
            en: "Inserted into terminal prompt — review or press Enter to run.",
            zh_cn: "已填入当前终端命令行，可直接编辑或按 Enter 执行。",
        },
        FeedbackExecuted => "feedback.executed" {
            en: "Command sent to terminal.",
            zh_cn: "命令已发送至终端执行。",
        },
        FeedbackNoActiveSession => "feedback.no_active_session" {
            en: "No active terminal session. Switch to a terminal tab first.",
            zh_cn: "当前没有活动的终端会话，请先切换到一个终端标签页。",
        },
        ErrorEnterApiKey => "error.enter_api_key" {
            en: "Enter an API key before clicking Set Key.",
            zh_cn: "请先输入 API 密钥，再点击保存。",
        },
        ErrorEnterPrompt => "error.enter_prompt" {
            en: "Describe the command you want to generate.",
            zh_cn: "请先描述你想要生成的命令。",
        },
        ErrorNoFailedCommand => "error.no_failed_command" {
            en: "No failed command recorded in the active session yet.",
            zh_cn: "当前会话尚未捕获到失败命令。",
        },
        ErrorNoOutputToSummarize => "error.no_output_to_summarize" {
            en: "Paste terminal output or run a command first to summarize.",
            zh_cn: "请先在终端运行命令，或粘贴需要总结的输出。",
        },
        ErrorRuntimeUnavailable => "error.runtime_unavailable" {
            en: "Async runtime unavailable.",
            zh_cn: "异步运行时暂不可用。",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = AiKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = AiKey::BUNDLE_ZH_CN;
pub const BUNDLES: &[TranslationBundle] = AiKey::BUNDLES;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_and_zh_cn_translations_have_strict_key_parity_and_no_empty_values() {
        pawsh_core::assert_catalog_valid!(AiKey);
    }
}
