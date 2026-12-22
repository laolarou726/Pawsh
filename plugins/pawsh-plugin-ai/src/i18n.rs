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
            en: "AI Assistant (BYOK)",
            zh_cn: "AI 助手 (BYOK)",
        },
        SectionProvider => "section.provider" {
            en: "Provider Profile",
            zh_cn: "模型服务商配置",
        },
        SectionCredentials => "section.credentials" {
            en: "OS Keychain Credentials",
            zh_cn: "系统钥匙串凭据管理",
        },
        SectionContext => "section.context" {
            en: "Context & Safety",
            zh_cn: "上下文与安全策略",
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
            zh_cn: "模型名称",
        },
        FieldBaseUrl => "field.base_url" {
            en: "Endpoint Base URL",
            zh_cn: "接口基础 URL",
        },
        FieldApiKey => "field.api_key" {
            en: "API Key",
            zh_cn: "API 密钥",
        },
        PlaceholderModel => "placeholder.model" {
            en: "e.g. gpt-4o-mini / claude-sonnet-4-20250514 / llama3.2",
            zh_cn: "例如 gpt-4o-mini / claude-sonnet-4-20250514 / llama3.2",
        },
        PlaceholderBaseUrl => "placeholder.base_url" {
            en: "https://api.openai.com/v1",
            zh_cn: "https://api.openai.com/v1",
        },
        PlaceholderApiKey => "placeholder.api_key" {
            en: "Stored in OS Keychain",
            zh_cn: "保存于系统钥匙串",
        },
        KeychainStored => "keychain.stored" {
            en: "Key stored in OS Keychain",
            zh_cn: "密钥已存储于系统钥匙串",
        },
        KeychainMissing => "keychain.missing" {
            en: "No API key stored",
            zh_cn: "尚未保存 API 密钥",
        },
        KeychainNotRequired => "keychain.not_required" {
            en: "No API key required (Local Ollama)",
            zh_cn: "无需 API 密钥（本地 Ollama）",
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
        ActionGenerate => "action.generate" {
            en: "Generate Command",
            zh_cn: "生成命令",
        },
        ActionExplainFix => "action.explain_fix" {
            en: "Explain & Fix",
            zh_cn: "诊断并修复",
        },
        ActionSummarize => "action.summarize" {
            en: "Summarize Output",
            zh_cn: "总结输出",
        },
        ActionInsertPrompt => "action.insert_prompt" {
            en: "Insert into Prompt",
            zh_cn: "插入提示符（不执行）",
        },
        ActionCopy => "action.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        ActionRunArm => "action.run_arm" {
            en: "Run (Confirm)",
            zh_cn: "运行（需确认）",
        },
        ActionRunConfirm => "action.run_confirm" {
            en: "Confirm & Run Command",
            zh_cn: "确认并运行命令",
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
        ToggleAllowHttp => "toggle.allow_http" {
            en: "Allow insecure HTTP (trusted LAN only)",
            zh_cn: "允许不安全的 HTTP（仅限受信任局域网）",
        },
        ToggleAllowHttpDesc => "toggle.allow_http_desc" {
            en: "localhost / 127.0.0.1 is always allowed.",
            zh_cn: "始终允许 localhost / 127.0.0.1。",
        },
        ToggleOsVerify => "toggle.os_verify" {
            en: "Require OS verification when reading API key",
            zh_cn: "读取 API 密钥时要求系统验证",
        },
        ToggleOsVerifyDesc => "toggle.os_verify_desc" {
            en: "Windows Hello / Touch ID if supported.",
            zh_cn: "支持时触发 Windows Hello / Touch ID。",
        },
        ToggleIncludeCwd => "toggle.include_cwd" {
            en: "Include current working directory (CWD)",
            zh_cn: "附带当前工作目录（CWD）上下文",
        },
        ToggleFailedBadge => "toggle.failed_badge" {
            en: "Show 'Explain & Fix' badge on failed commands",
            zh_cn: "命令失败时显示「诊断并修复」徽章",
        },
        OverlayTitle => "overlay.title" {
            en: "AI Terminal Assistant",
            zh_cn: "AI 终端助手",
        },
        ModeGenerate => "mode.generate" {
            en: "Generate Command",
            zh_cn: "生成命令",
        },
        ModeExplain => "mode.explain" {
            en: "Explain & Fix",
            zh_cn: "失败诊断与修复",
        },
        ModeSummarize => "mode.summarize" {
            en: "Summarize Output",
            zh_cn: "日志输出总结",
        },
        PlaceholderPrompt => "placeholder.prompt" {
            en: "Describe the shell command you need (e.g. find large log files modified in last 24h)…",
            zh_cn: "描述你需要的 Shell 命令（例如：查找过去 24 小时修改过的大型日志文件）…",
        },
        PlaceholderOutput => "placeholder.output" {
            en: "Paste terminal output or leave blank to summarize the active session's recent output…",
            zh_cn: "粘贴终端输出文本，或留空以自动总结当前会话最近输出…",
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
            zh_cn: "正在生成…",
        },
        StatusTesting => "status.testing" {
            en: "Testing connection…",
            zh_cn: "正在测试连接…",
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
            en: "Root Cause Diagnosis",
            zh_cn: "失败原因分析",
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
            en: "PRODUCTION WARNING",
            zh_cn: "生产环境警告",
        },
        SafetyProdBody => "safety.prod_body" {
            en: "PRODUCTION session. Review carefully before running.",
            zh_cn: "当前为 PRODUCTION 会话，运行前请仔细检查。",
        },
        SafetyStagingTitle => "safety.staging_title" {
            en: "STAGING WARNING",
            zh_cn: "预发布环境警告",
        },
        SafetyStagingBody => "safety.staging_body" {
            en: "STAGING session. Confirm before running.",
            zh_cn: "当前为 STAGING 会话，运行前请确认。",
        },
        SafetyConfirmElevated => "safety.confirm_elevated" {
            en: "I reviewed this command for this environment",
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
            en: "API key saved securely to OS Keychain.",
            zh_cn: "API 密钥已安全保存至系统钥匙串。",
        },
        FeedbackKeyCleared => "feedback.key_cleared" {
            en: "API key removed from OS Keychain.",
            zh_cn: "已从系统钥匙串移除 API 密钥。",
        },
        FeedbackCopied => "feedback.copied" {
            en: "Command copied to clipboard.",
            zh_cn: "已复制命令到剪贴板。",
        },
        FeedbackInserted => "feedback.inserted" {
            en: "Command inserted into terminal prompt (not executed).",
            zh_cn: "已将命令插入终端提示符（未按下回车）。",
        },
        FeedbackExecuted => "feedback.executed" {
            en: "Confirmed command sent to terminal.",
            zh_cn: "已确认并将命令发送至终端执行。",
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
