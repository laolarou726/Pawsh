//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.ai`.

use pawsh_core::{Locale, TranslationBundle};

const EN: &[(&str, &str)] = &[
    ("ai.tab.label", "AI Assistant"),
    ("ai.settings.title", "BYOK AI Assistant (Optional)"),
    (
        "ai.settings.subtitle",
        "Bring your own API key or connect to local Ollama. Disabled by default with zero background traffic; commands are never auto-executed.",
    ),
    ("ai.section.provider", "Provider Profile"),
    ("ai.section.credentials", "OS Keychain Credentials"),
    ("ai.section.context", "Context & Safety"),
    ("ai.provider.openai", "OpenAI"),
    ("ai.provider.anthropic", "Anthropic"),
    ("ai.provider.gemini", "Google Gemini"),
    ("ai.provider.openai_compatible", "OpenAI-Compatible"),
    ("ai.provider.ollama", "Local Ollama"),
    ("ai.field.model", "Model"),
    ("ai.field.base_url", "Endpoint Base URL"),
    ("ai.field.api_key", "API Key (stored in OS Keychain only)"),
    (
        "ai.placeholder.model",
        "e.g. gpt-4o-mini / claude-sonnet-4-20250514 / llama3.2",
    ),
    ("ai.placeholder.base_url", "https://api.openai.com/v1"),
    (
        "ai.placeholder.api_key",
        "Paste API key to save securely in OS Keychain (never written to config.toml)",
    ),
    ("ai.keychain.stored", "Key stored in OS Keychain"),
    ("ai.keychain.missing", "No API key stored"),
    (
        "ai.keychain.not_required",
        "No API key required (Local Ollama)",
    ),
    ("ai.keychain.backend", "Vault: {backend}"),
    (
        "ai.keychain.security_note",
        "API keys are encrypted in your OS Credential Store and zeroed from memory after use. They are never serialized to config.toml or logs.",
    ),
    ("ai.action.set_key", "Set Key"),
    ("ai.action.test_key", "Test Connection"),
    ("ai.action.clear_key", "Clear Key"),
    ("ai.action.open_assistant", "Open AI Assistant"),
    ("ai.action.generate", "Synthesize Command"),
    ("ai.action.explain_fix", "Explain & Fix"),
    ("ai.action.summarize", "Summarize Output"),
    ("ai.action.insert_prompt", "Insert into Prompt"),
    ("ai.action.copy", "Copy"),
    ("ai.action.run_arm", "Run (Confirm)"),
    ("ai.action.run_confirm", "Confirm & Run Command"),
    ("ai.action.cancel", "Cancel"),
    ("ai.action.close", "Close"),
    ("ai.action.reset_defaults", "Reset to Defaults"),
    (
        "ai.toggle.allow_http",
        "Allow insecure HTTP (trusted LAN only)",
    ),
    (
        "ai.toggle.allow_http_desc",
        "Loopback endpoints (localhost/127.0.0.1) are always allowed for Ollama and local inference servers.",
    ),
    (
        "ai.toggle.os_verify",
        "Require OS verification when reading API key",
    ),
    (
        "ai.toggle.os_verify_desc",
        "Prompt Windows Hello / Touch ID when unlocking stored API keys if supported by your OS.",
    ),
    (
        "ai.toggle.include_cwd",
        "Include current working directory (CWD)",
    ),
    (
        "ai.toggle.include_cwd_desc",
        "Send the active pane's current directory alongside OS and shell type for more accurate commands.",
    ),
    (
        "ai.toggle.failed_badge",
        "Show one-click 'Explain & Fix' status badge on failed commands",
    ),
    (
        "ai.toggle.failed_badge_desc",
        "Displays a subtle clickable pill in the status bar when an OSC 133 command exits with a non-zero code.",
    ),
    ("ai.overlay.title", "AI Terminal Assistant"),
    (
        "ai.overlay.subtitle",
        "Generate commands, diagnose failed blocks, or summarize logs. Never auto-executes.",
    ),
    ("ai.mode.generate", "Generate Command"),
    ("ai.mode.explain", "Explain & Fix"),
    ("ai.mode.summarize", "Summarize Output"),
    (
        "ai.placeholder.prompt",
        "Describe the shell command you need (e.g. find large log files modified in last 24h)…",
    ),
    (
        "ai.placeholder.output",
        "Paste terminal output or leave blank to summarize the active session's recent output…",
    ),
    ("ai.context.shell", "Shell: {shell}"),
    ("ai.context.os", "OS: {os}"),
    ("ai.context.cwd", "CWD: {cwd}"),
    ("ai.context.env", "Env: {env}"),
    ("ai.status.idle", "Ready"),
    ("ai.status.busy", "Thinking…"),
    ("ai.status.testing", "Testing connection…"),
    (
        "ai.preview.heading",
        "Proposed Command (Never Auto-Executed)",
    ),
    ("ai.preview.explanation", "Explanation"),
    ("ai.preview.diagnosis", "Root Cause Diagnosis"),
    ("ai.preview.risk_warnings", "Safety Warnings"),
    (
        "ai.preview.confirm_run_prompt",
        "Confirm executing this command in the active terminal?",
    ),
    ("ai.safety.prod_title", "ELEVATED PRODUCTION WARNING"),
    (
        "ai.safety.prod_body",
        "Active session is tagged PRODUCTION. Review every flag carefully and confirm before inserting or running any AI-generated command.",
    ),
    ("ai.safety.staging_title", "STAGING ENVIRONMENT WARNING"),
    (
        "ai.safety.staging_body",
        "Active session is tagged STAGING. Explicitly confirm before inserting or running this command.",
    ),
    (
        "ai.safety.confirm_elevated",
        "I have reviewed this command and accept responsibility for this elevated environment",
    ),
    ("ai.failed.badge", "Exit {code} · Explain & Fix"),
    (
        "ai.failed.last_command",
        "Failed command (exit {code}): {cmd}",
    ),
    (
        "ai.failed.none",
        "No failed OSC 133 command recorded in the active session yet.",
    ),
    ("ai.summary.heading", "Output Summary"),
    ("ai.summary.root_causes", "Error Root Causes"),
    ("ai.summary.metrics", "Key Metrics"),
    ("ai.summary.next_steps", "Recommended Next Steps"),
    (
        "ai.feedback.key_saved",
        "API key saved securely to OS Keychain.",
    ),
    (
        "ai.feedback.key_cleared",
        "API key removed from OS Keychain.",
    ),
    ("ai.feedback.copied", "Command copied to clipboard."),
    (
        "ai.feedback.inserted",
        "Command inserted into terminal prompt (not executed).",
    ),
    (
        "ai.feedback.executed",
        "Confirmed command sent to terminal.",
    ),
];

const ZH_CN: &[(&str, &str)] = &[
    ("ai.tab.label", "AI 助手"),
    ("ai.settings.title", "BYOK AI 终端助手（可选）"),
    (
        "ai.settings.subtitle",
        "自带 API 密钥或连接本地 Ollama。默认关闭且零后台请求；生成的命令绝不自动执行。",
    ),
    ("ai.section.provider", "模型服务商配置"),
    ("ai.section.credentials", "系统钥匙串凭据管理"),
    ("ai.section.context", "上下文与安全策略"),
    ("ai.provider.openai", "OpenAI"),
    ("ai.provider.anthropic", "Anthropic"),
    ("ai.provider.gemini", "Google Gemini"),
    ("ai.provider.openai_compatible", "OpenAI 兼容接口"),
    ("ai.provider.ollama", "本地 Ollama"),
    ("ai.field.model", "模型名称"),
    ("ai.field.base_url", "接口基础 URL"),
    ("ai.field.api_key", "API 密钥（仅存储于系统钥匙串）"),
    (
        "ai.placeholder.model",
        "例如 gpt-4o-mini / claude-sonnet-4-20250514 / llama3.2",
    ),
    ("ai.placeholder.base_url", "https://api.openai.com/v1"),
    (
        "ai.placeholder.api_key",
        "粘贴 API 密钥以加密保存至系统钥匙串（绝不写入 config.toml）",
    ),
    ("ai.keychain.stored", "密钥已存储于系统钥匙串"),
    ("ai.keychain.missing", "尚未保存 API 密钥"),
    ("ai.keychain.not_required", "无需 API 密钥（本地 Ollama）"),
    ("ai.keychain.backend", "凭据库：{backend}"),
    (
        "ai.keychain.security_note",
        "API 密钥由操作系统凭据库加密存储，使用后立即从内存清零，绝不会序列化至 config.toml 或日志。",
    ),
    ("ai.action.set_key", "保存密钥"),
    ("ai.action.test_key", "测试连接"),
    ("ai.action.clear_key", "清除密钥"),
    ("ai.action.open_assistant", "打开 AI 助手"),
    ("ai.action.generate", "生成命令"),
    ("ai.action.explain_fix", "诊断并修复"),
    ("ai.action.summarize", "总结输出"),
    ("ai.action.insert_prompt", "插入提示符（不执行）"),
    ("ai.action.copy", "复制"),
    ("ai.action.run_arm", "运行（需确认）"),
    ("ai.action.run_confirm", "确认并运行命令"),
    ("ai.action.cancel", "取消"),
    ("ai.action.close", "关闭"),
    ("ai.action.reset_defaults", "恢复默认设置"),
    (
        "ai.toggle.allow_http",
        "允许不安全的 HTTP（仅限受信任局域网）",
    ),
    (
        "ai.toggle.allow_http_desc",
        "本地回环地址（localhost/127.0.0.1）始终允许用于 Ollama 及本地推理服务。",
    ),
    ("ai.toggle.os_verify", "读取 API 密钥时要求系统验证"),
    (
        "ai.toggle.os_verify_desc",
        "在支持的系统上解锁已保存密钥时触发 Windows Hello / Touch ID 验证。",
    ),
    ("ai.toggle.include_cwd", "附带当前工作目录（CWD）上下文"),
    (
        "ai.toggle.include_cwd_desc",
        "与操作系统和 Shell 类型一起发送当前目录路径，提高命令生成准确度。",
    ),
    (
        "ai.toggle.failed_badge",
        "命令失败时在状态栏显示一键「诊断并修复」入口",
    ),
    (
        "ai.toggle.failed_badge_desc",
        "当 OSC 133 命令返回非零退出码时，在状态栏显示可点击的诊断提示徽章。",
    ),
    ("ai.overlay.title", "AI 终端助手"),
    (
        "ai.overlay.subtitle",
        "自然语言生成命令、一键诊断失败命令块或总结输出日志；严格禁止自动执行。",
    ),
    ("ai.mode.generate", "生成命令"),
    ("ai.mode.explain", "失败诊断与修复"),
    ("ai.mode.summarize", "日志输出总结"),
    (
        "ai.placeholder.prompt",
        "描述你需要的 Shell 命令（例如：查找过去 24 小时修改过的大型日志文件）…",
    ),
    (
        "ai.placeholder.output",
        "粘贴终端输出文本，或留空以自动总结当前会话最近输出…",
    ),
    ("ai.context.shell", "Shell：{shell}"),
    ("ai.context.os", "系统：{os}"),
    ("ai.context.cwd", "目录：{cwd}"),
    ("ai.context.env", "环境：{env}"),
    ("ai.status.idle", "就绪"),
    ("ai.status.busy", "正在生成…"),
    ("ai.status.testing", "正在测试连接…"),
    ("ai.preview.heading", "建议命令预览（绝不自动执行）"),
    ("ai.preview.explanation", "命令说明"),
    ("ai.preview.diagnosis", "失败原因分析"),
    ("ai.preview.risk_warnings", "安全风险提示"),
    (
        "ai.preview.confirm_run_prompt",
        "确认在当前活动终端中执行此命令吗？",
    ),
    ("ai.safety.prod_title", "生产环境高危警告"),
    (
        "ai.safety.prod_body",
        "当前会话已标记为 PRODUCTION（生产环境）。在插入或运行任何 AI 生成的命令前，请逐项检查参数并明确确认。",
    ),
    ("ai.safety.staging_title", "预发布环境警告"),
    (
        "ai.safety.staging_body",
        "当前会话已标记为 STAGING（预发布环境）。请在插入或运行命令前明确确认。",
    ),
    (
        "ai.safety.confirm_elevated",
        "我已仔细审查该命令，并确认在高风险环境中继续操作",
    ),
    ("ai.failed.badge", "退出码 {code} · 诊断修复"),
    ("ai.failed.last_command", "失败命令（退出码 {code}）：{cmd}"),
    (
        "ai.failed.none",
        "当前活动会话尚无失败的 OSC 133 命令记录。",
    ),
    ("ai.summary.heading", "输出摘要"),
    ("ai.summary.root_causes", "错误根因"),
    ("ai.summary.metrics", "关键指标"),
    ("ai.summary.next_steps", "建议后续步骤"),
    ("ai.feedback.key_saved", "API 密钥已安全保存至系统钥匙串。"),
    ("ai.feedback.key_cleared", "已从系统钥匙串移除 API 密钥。"),
    ("ai.feedback.copied", "已复制命令到剪贴板。"),
    (
        "ai.feedback.inserted",
        "已将命令插入终端提示符（未按下回车）。",
    ),
    ("ai.feedback.executed", "已确认并将命令发送至终端执行。"),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("", Locale::En, EN),
    TranslationBundle::new("", Locale::ZhCn, ZH_CN),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_translations_have_strict_key_parity_and_no_empty_values() {
        let en_keys: Vec<&str> = EN.iter().map(|(k, _)| *k).collect();
        let zh_keys: Vec<&str> = ZH_CN.iter().map(|(k, _)| *k).collect();

        let en_set: BTreeSet<&str> = en_keys.iter().copied().collect();
        let zh_set: BTreeSet<&str> = zh_keys.iter().copied().collect();

        assert_eq!(en_set.len(), en_keys.len(), "duplicate EN i18n keys");
        assert_eq!(zh_set.len(), zh_keys.len(), "duplicate zh-CN i18n keys");
        assert_eq!(en_set, zh_set, "EN and zh-CN i18n keys must match exactly");

        for (k, v) in EN.iter().chain(ZH_CN.iter()) {
            assert!(!k.trim().is_empty(), "empty i18n key");
            assert!(!v.trim().is_empty(), "empty i18n value for key '{k}'");
        }

        let zh_map: std::collections::HashMap<&str, &str> = ZH_CN.iter().copied().collect();
        for &(k, en_val) in EN {
            let zh_val = zh_map[k];
            let en_ph = extract_placeholders(en_val);
            let zh_ph = extract_placeholders(zh_val);
            assert_eq!(
                en_ph, zh_ph,
                "placeholder mismatch for key '{k}': EN={en_ph:?} vs ZH={zh_ph:?}"
            );
        }
    }

    fn extract_placeholders(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '{' {
                let mut name = String::new();
                for c in chars.by_ref() {
                    if c == '}' {
                        if !name.is_empty() {
                            out.insert(name);
                        }
                        break;
                    }
                    name.push(c);
                }
            }
        }
        out
    }
}
