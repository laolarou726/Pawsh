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
            en: "gpt-4o-mini, claude-sonnet-4, llama3.2",
            zh_cn: "gpt-4o-mini、claude-sonnet-4、llama3.2",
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
            zh_cn: "插入提示符",
        },
        ActionCopy => "action.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        ActionRunArm => "action.run_arm" {
            en: "Run",
            zh_cn: "运行",
        },
        ActionRunConfirm => "action.run_confirm" {
            en: "Confirm Run",
            zh_cn: "确认运行",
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
        ModeGenerate => "mode.generate" {
            en: "Generate Command",
            zh_cn: "生成命令",
        },
        ModeExplain => "mode.explain" {
            en: "Explain & Fix",
            zh_cn: "诊断并修复",
        },
        ModeSummarize => "mode.summarize" {
            en: "Summarize Output",
            zh_cn: "总结输出",
        },
        PlaceholderPrompt => "placeholder.prompt" {
            en: "Describe the command you need…",
            zh_cn: "描述你需要的命令…",
        },
        PlaceholderOutput => "placeholder.output" {
            en: "Paste output, or leave blank for recent output…",
            zh_cn: "粘贴输出，或留空以总结最近输出…",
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
            en: "Command copied.",
            zh_cn: "已复制命令。",
        },
        FeedbackInserted => "feedback.inserted" {
            en: "Inserted into prompt.",
            zh_cn: "已插入提示符。",
        },
        FeedbackExecuted => "feedback.executed" {
            en: "Sent to terminal.",
            zh_cn: "已发送至终端。",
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
