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
        SectionLimits => "section.limits" {
            en: "Generation & Retry Limits",
            zh_cn: "生成参数与重试限制",
        },
        SectionPricing => "section.pricing" {
            en: "Token Pricing (USD / 1M)",
            zh_cn: "令牌定价（美元 / 百万 Token）",
        },
        ActionFetchModels => "models.action.fetch" {
            en: "Fetch Models",
            zh_cn: "获取模型列表",
        },
        StatusFetchingModels => "models.status.fetching" {
            en: "Fetching…",
            zh_cn: "获取中…",
        },
        ModelsAvailableCount => "models.available_count" (fn models_available_count(count)) {
            en: "Available models ({count}) — click to select or type a custom ID above",
            zh_cn: "可用模型（{count}）— 点击选择，或在上方手动输入自定义模型 ID",
        },
        ModelsEmpty => "models.empty" {
            en: "Provider returned no compatible chat models.",
            zh_cn: "服务商未返回可用的对话模型。",
        },
        ModelsFetchSuccess => "models.fetch_success" (fn models_fetch_success(count)) {
            en: "Loaded {count} models from provider.",
            zh_cn: "已从服务商加载 {count} 个模型。",
        },
        FieldMaxTokens => "limits.max_tokens.label" {
            en: "Max Output Tokens",
            zh_cn: "最大输出 Token 数",
        },
        DescMaxTokens => "limits.max_tokens.desc" {
            en: "Per-provider response cap (64–128,000). Applied to the active provider profile.",
            zh_cn: "按服务商独立配置的响应上限（64–128,000），作用于当前服务商配置。",
        },
        FieldTemperature => "limits.temperature.label" {
            en: "Temperature",
            zh_cn: "采样温度（Temperature）",
        },
        DescTemperatureRange => "limits.temperature.desc" (fn desc_temperature_range(max)) {
            en: "Controls randomness (0.0–{max} for this provider). Lower values give more deterministic commands.",
            zh_cn: "控制输出随机性（当前服务商支持 0.0–{max}），较低值生成命令更稳定。",
        },
        HintReasoningTempOmitted => "limits.temperature.omitted_reasoning" {
            en: "Note: Reasoning models (o1/o3/o4) ignore temperature; Pawsh omits it automatically.",
            zh_cn: "提示：推理模型（o1/o3/o4）不支持 temperature 参数，Pawsh 将自动省略。",
        },
        FieldMaxRetries => "limits.max_retries.label" {
            en: "Automatic Retries (429 / 5xx)",
            zh_cn: "自动重试次数（429 / 5xx）",
        },
        DescMaxRetries => "limits.max_retries.desc" {
            en: "Retries rate-limited (429) and server errors (5xx) with Retry-After and exponential backoff (0–6).",
            zh_cn: "遇到限流（429）或服务端错误（5xx）时按 Retry-After 与指数退避自动重试（0–6 次）。",
        },
        PricingOverview => "pricing.overview" {
            en: "Estimated USD cost per 1M input/output tokens. Local Ollama models default to $0.00; customize or add any model below.",
            zh_cn: "按每百万输入/输出 Token 的美元单价估算费用。本地 Ollama 默认 $0.00，可在下方自定义或添加任意模型价格。",
        },
        FieldPriceEditor => "pricing.editor.label" {
            en: "Add or Override Model Price",
            zh_cn: "添加或覆盖模型单价",
        },
        PlaceholderPriceModel => "pricing.placeholder.model" {
            en: "Model ID (e.g. gpt-4o-mini)",
            zh_cn: "模型 ID（如 gpt-4o-mini）",
        },
        PlaceholderPriceInput => "pricing.placeholder.input" {
            en: "In $/1M",
            zh_cn: "输入 $/1M",
        },
        PlaceholderPriceOutput => "pricing.placeholder.output" {
            en: "Out $/1M",
            zh_cn: "输出 $/1M",
        },
        ActionSavePrice => "pricing.action.save" {
            en: "Save",
            zh_cn: "保存",
        },
        ActionResetPrices => "pricing.action.reset" {
            en: "Reset Prices",
            zh_cn: "重置默认价格",
        },
        ActionEditPrice => "pricing.action.edit" {
            en: "Edit model price",
            zh_cn: "编辑模型单价",
        },
        ActionRemovePrice => "pricing.action.remove" {
            en: "Remove custom price",
            zh_cn: "移除自定义单价",
        },
        BadgeCustomPrice => "pricing.badge.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        PricingEmptyModelError => "pricing.error.empty_model" {
            en: "Enter a model ID first.",
            zh_cn: "请先输入模型 ID。",
        },
        PricingEmptyPriceError => "pricing.error.empty_price" {
            en: "Enter a numeric USD price.",
            zh_cn: "请输入美元数字价格。",
        },
        PricingInvalidPriceError => "pricing.error.invalid_price" (fn pricing_invalid_price_error(value)) {
            en: "Invalid price '{value}'.",
            zh_cn: "无效价格“{value}”。",
        },
        PricingNegativePriceError => "pricing.error.negative_price" {
            en: "Price must be a non-negative number.",
            zh_cn: "价格必须为非负数。",
        },
        PricingTooHighPriceError => "pricing.error.too_high_price" (fn pricing_too_high_price_error(max)) {
            en: "Price must be <= ${max}.",
            zh_cn: "价格不能超过 ${max}。",
        },
        PricingSavedFeedback => "pricing.feedback.saved" (fn pricing_saved_feedback(model)) {
            en: "Saved pricing override for {model}.",
            zh_cn: "已保存 {model} 的自定义单价。",
        },
        PricingResetFeedback => "pricing.feedback.reset" {
            en: "Model pricing restored to built-in defaults.",
            zh_cn: "模型价格表已恢复为内置默认值。",
        },
        RetryRateLimited => "retry.rate_limited" (fn retry_rate_limited(secs, attempt, max)) {
            en: "Rate limited — retrying in {secs}s ({attempt}/{max})…",
            zh_cn: "触发频率限制 — {secs} 秒后重试（{attempt}/{max}）…",
        },
        RetryServerError => "retry.server_error" (fn retry_server_error(status, secs, attempt, max)) {
            en: "Provider error ({status}) — retrying in {secs}s ({attempt}/{max})…",
            zh_cn: "服务商临时错误（{status}）— {secs} 秒后重试（{attempt}/{max}）…",
        },
        RetryNetworkError => "retry.network_error" (fn retry_network_error(secs, attempt, max)) {
            en: "Connection interrupted — retrying in {secs}s ({attempt}/{max})…",
            zh_cn: "连接中断 — {secs} 秒后重试（{attempt}/{max}）…",
        },
        UsageMsgInOut => "usage.msg_in_out" (fn usage_msg_in_out(input, output)) {
            en: "{input} in / {output} out",
            zh_cn: "输入 {input} / 输出 {output}",
        },
        UsageMsgInOutCost => "usage.msg_in_out_cost" (fn usage_msg_in_out_cost(input, output, cost)) {
            en: "{input} in / {output} out · {cost}",
            zh_cn: "输入 {input} / 输出 {output} · {cost}",
        },
        UsageMsgTotal => "usage.msg_total" (fn usage_msg_total(total)) {
            en: "{total} tokens",
            zh_cn: "{total} tokens",
        },
        UsageMsgTotalCost => "usage.msg_total_cost" (fn usage_msg_total_cost(total, cost)) {
            en: "{total} tokens · {cost}",
            zh_cn: "{total} tokens · {cost}",
        },
        UsageSessionTotal => "usage.session_total" (fn usage_session_total(total)) {
            en: "Session: {total} tokens",
            zh_cn: "本会话：{total} tokens",
        },
        UsageSessionTotalCost => "usage.session_total_cost" (fn usage_session_total_cost(total, cost)) {
            en: "Session: {total} tokens · {cost}",
            zh_cn: "本会话：{total} tokens · {cost}",
        },
        TooltipResetSessionUsage => "usage.tooltip_reset" {
            en: "Reset session token & cost counters",
            zh_cn: "重置本会话 Token 与费用统计",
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
        ModeChat => "mode.chat" {
            en: "Chat",
            zh_cn: "对话",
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
        // Multi-turn chat mode
        ChatScopeSession => "chat.scope.session" {
            en: "Session",
            zh_cn: "会话",
        },
        ChatScopeWorkspace => "chat.scope.workspace" {
            en: "Workspace",
            zh_cn: "工作区",
        },
        ChatNewConversation => "chat.action.new" {
            en: "New",
            zh_cn: "新建",
        },
        ChatTooltipNew => "chat.tooltip.new" {
            en: "Start a new conversation",
            zh_cn: "新建对话",
        },
        ChatTooltipRename => "chat.tooltip.rename" {
            en: "Rename conversation",
            zh_cn: "重命名对话",
        },
        ChatTooltipDelete => "chat.tooltip.delete" {
            en: "Delete conversation",
            zh_cn: "删除对话",
        },
        ChatRenamePlaceholder => "chat.rename.placeholder" {
            en: "Conversation title…",
            zh_cn: "输入对话标题…",
        },
        ChatRenameSave => "chat.rename.save" {
            en: "Save",
            zh_cn: "保存",
        },
        ChatDeleteConfirmPrompt => "chat.delete.confirm_prompt" (fn chat_delete_confirm(title)) {
            en: "Delete \"{title}\"?",
            zh_cn: "确定删除「{title}」？",
        },
        ChatDeleteConfirmBtn => "chat.delete.confirm_btn" {
            en: "Delete",
            zh_cn: "确认删除",
        },
        ChatDefaultTitle => "chat.default_title" {
            en: "New Chat",
            zh_cn: "新对话",
        },
        ChatTurnCount => "chat.turn_count" (fn chat_turn_count(count)) {
            en: "{count} msgs",
            zh_cn: "{count} 条",
        },
        ChatEmptyTitle => "chat.empty.title" {
            en: "Multi-Turn Terminal Chat",
            zh_cn: "多轮终端对话",
        },
        ChatEmptyDesc => "chat.empty.desc" {
            en: "Ask questions, attach terminal context chips below, and safely insert or copy Markdown code blocks (never auto-run).",
            zh_cn: "围绕当前终端提问、挂载下方上下文标签，并安全填入或复制 Markdown 代码块（绝不自动执行）。",
        },
        ChatInputPlaceholder => "chat.input.placeholder" {
            en: "Ask a question or follow-up… (Enter to send)",
            zh_cn: "输入问题或追问…（按 Enter 发送）",
        },
        ActionSend => "action.send" {
            en: "Send",
            zh_cn: "发送",
        },
        ChatRoleUser => "chat.role.user" {
            en: "You",
            zh_cn: "你",
        },
        ChatRoleAssistant => "chat.role.assistant" {
            en: "Assistant",
            zh_cn: "助手",
        },
        ChatFeedbackCreated => "chat.feedback.created" {
            en: "Started a new conversation.",
            zh_cn: "已新建对话。",
        },
        ChatFeedbackRenamed => "chat.feedback.renamed" {
            en: "Conversation renamed.",
            zh_cn: "对话已重命名。",
        },
        ChatFeedbackDeleted => "chat.feedback.deleted" {
            en: "Conversation deleted.",
            zh_cn: "对话已删除。",
        },
        ChatFeedbackReloaded => "chat.feedback.reloaded" {
            en: "Chat history reloaded.",
            zh_cn: "已重新加载对话历史。",
        },
        ChatErrorEmptyMessage => "chat.error.empty_message" {
            en: "Enter a message before sending.",
            zh_cn: "请先输入消息内容。",
        },
        ChatErrorEmptyTitle => "chat.error.empty_title" {
            en: "Conversation title cannot be empty.",
            zh_cn: "对话标题不能为空。",
        },
        ChatStorageEncrypted => "chat.storage.encrypted" {
            en: "Vault Encrypted",
            zh_cn: "保险库加密",
        },
        ChatStorageLocal => "chat.storage.local" {
            en: "Local",
            zh_cn: "本地存储",
        },
        ChatStorageVaultLocked => "chat.storage.vault_locked" {
            en: "Vault Locked",
            zh_cn: "保险库已锁定",
        },
        ChatPersistenceErrorTitle => "chat.persistence.error_title" {
            en: "Chat History Error",
            zh_cn: "对话历史存储异常",
        },
        ChatVaultLockedTitle => "chat.persistence.vault_locked_title" {
            en: "Encrypted Chat History Locked",
            zh_cn: "加密对话历史已锁定",
        },
        ChatVaultLockedBody => "chat.persistence.vault_locked_body" {
            en: "Unlock Cloud Sync Vault to decrypt and save your persisted conversations.",
            zh_cn: "请先解锁云同步保险库，以解密加载并保存你的对话记录。",
        },
        ChatActionReloadHistory => "chat.action.reload_history" {
            en: "Reload",
            zh_cn: "重新加载",
        },
        ChatErrorDecryptFailed => "chat.persistence.decrypt_failed" (fn chat_error_decrypt_failed(detail)) {
            en: "Failed to decrypt chat history (wrong vault key or tampered file): {detail}",
            zh_cn: "解密对话历史失败（保险库密钥不匹配或文件被篡改）：{detail}",
        },
        ChatErrorCorruptFile => "chat.persistence.corrupt_file" (fn chat_error_corrupt_file(detail)) {
            en: "Corrupt or unsupported chat history file (not overwritten): {detail}",
            zh_cn: "对话历史文件损坏或格式不受支持（已保护原文件未覆盖）：{detail}",
        },
        ChatErrorIo => "chat.persistence.io_error" (fn chat_error_io(detail)) {
            en: "Chat history storage I/O error: {detail}",
            zh_cn: "对话历史存储读写错误：{detail}",
        },
        // Attachable context chips
        ChipsHeading => "chips.heading" {
            en: "Context",
            zh_cn: "上下文",
        },
        ChipSelection => "chips.selection" {
            en: "Selection",
            zh_cn: "选中文本",
        },
        ChipLastCommand => "chips.last_command" {
            en: "Last Cmd",
            zh_cn: "上条命令",
        },
        ChipCwd => "chips.cwd" {
            en: "CWD",
            zh_cn: "工作目录",
        },
        ChipGitStatus => "chips.git_status" {
            en: "Git",
            zh_cn: "Git 状态",
        },
        ChipRecentErrors => "chips.recent_errors" {
            en: "Errors",
            zh_cn: "近期错误",
        },
        ChipTooltipRefresh => "chips.tooltip.refresh" {
            en: "Refresh terminal selection and Git status",
            zh_cn: "刷新终端选中内容与 Git 状态",
        },
        ChipUnavailableSelection => "chips.unavailable.selection" {
            en: "No text selected in the active terminal",
            zh_cn: "当前终端未选中文本",
        },
        ChipUnavailableLastCmd => "chips.unavailable.last_cmd" {
            en: "No finished OSC 133 command block yet",
            zh_cn: "当前会话尚无已完成的命令块",
        },
        ChipUnavailableCwd => "chips.unavailable.cwd" {
            en: "Active working directory unavailable",
            zh_cn: "无法获取当前工作目录",
        },
        ChipUnavailableGit => "chips.unavailable.git" {
            en: "Not a local Git repository or status timed out",
            zh_cn: "非本地 Git 仓库或状态获取超时",
        },
        ChipUnavailableErrors => "chips.unavailable.errors" {
            en: "No recent errors captured in this session",
            zh_cn: "当前会话暂无近期错误记录",
        },
        ChipGitLoading => "chips.git.loading" {
            en: "Git…",
            zh_cn: "Git…",
        },
        ChipGitClean => "chips.git.clean" {
            en: "clean",
            zh_cn: "干净",
        },
        ChipErrorsCount => "chips.errors.count" (fn chip_errors_count(count)) {
            en: "{count} err",
            zh_cn: "{count} 错",
        },
        ChipExitCode => "chips.exit_code" (fn chip_exit_code(code)) {
            en: "exit {code}",
            zh_cn: "退出 {code}",
        },
        ChipAttachedBadge => "chips.attached_badge" (fn chip_attached_badge(count)) {
            en: "{count} attached",
            zh_cn: "已挂载 {count} 项",
        },
        // Markdown code block actions
        MarkdownCodeGeneric => "markdown.code.generic" {
            en: "code",
            zh_cn: "代码",
        },
        MarkdownStreamingBlock => "markdown.code.streaming" {
            en: "Streaming…",
            zh_cn: "输出中…",
        },
        MarkdownCodeCopied => "markdown.code.copied" {
            en: "Code block copied to clipboard.",
            zh_cn: "代码块已复制到剪贴板。",
        },
        MarkdownCodeInserted => "markdown.code.inserted" {
            en: "Code inserted into terminal prompt — review or press Enter to run.",
            zh_cn: "代码已填入当前终端命令行，可检查后按 Enter 执行（绝不自动执行）。",
        },
        MarkdownCodeElevatedRequired => "markdown.code.elevated_required" (fn markdown_code_elevated_required(tier)) {
            en: "Confirm elevated {tier} review above before inserting commands.",
            zh_cn: "请先在上方勾选 {tier} 环境确认后再填入命令。",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.ai` (`cmd.*`).
    pub catalog AiCmdKey (namespace = "cmd") {
        ChatTitle => "pawsh.ai.chat.title" {
            en: "AI: Open Multi-Turn Chat",
            zh_cn: "AI：打开多轮对话",
        },
        ChatDesc => "pawsh.ai.chat.desc" {
            en: "Chat interactively with terminal context chips, Markdown code blocks, and encrypted history",
            zh_cn: "携带终端上下文标签进行多轮 AI 对话，支持 Markdown 代码块安全填入与加密历史",
        },
        AgentTitle => "pawsh.ai.agent.title" {
            en: "AI: Open Agent Mode (Approval-Gated)",
            zh_cn: "AI：打开人工审批代理模式",
        },
        AgentDesc => "pawsh.ai.agent.desc" {
            en: "Run multi-step shell, file read, and MCP tool workflows with mandatory per-step approval and audit log",
            zh_cn: "多步骤规划执行终端命令、受限文件读取与 MCP 工具调用，每步强制人工批准并记录审计日志",
        },
        GenerateTitle => "pawsh.ai.generate_command.title" {
            en: "AI: Generate Shell Command",
            zh_cn: "AI：生成终端命令",
        },
        GenerateDesc => "pawsh.ai.generate_command.desc" {
            en: "Synthesize a shell command from natural language with active shell/OS/CWD context (never auto-executes)",
            zh_cn: "根据自然语言及当前 Shell/系统/目录上下文生成命令（仅预览，绝不自动执行）",
        },
        ExplainTitle => "pawsh.ai.explain_failed_command.title" {
            en: "AI: Explain & Fix Last Failed Command",
            zh_cn: "AI：诊断并修复上条失败命令",
        },
        ExplainDesc => "pawsh.ai.explain_failed_command.desc" {
            en: "Diagnose the last failed OSC 133 command block and suggest a preview-only fix command",
            zh_cn: "分析最近一条失败的 OSC 133 命令块并给出可预览填入的修复建议",
        },
        SummarizeTitle => "pawsh.ai.summarize_output.title" {
            en: "AI: Summarize Terminal Output / Logs",
            zh_cn: "AI：总结终端输出 / 日志",
        },
        SummarizeDesc => "pawsh.ai.summarize_output.desc" {
            en: "Summarize selected terminal text or recent output into root causes, metrics, and next steps",
            zh_cn: "将选中文本或最近终端输出提炼为错误根因、关键指标与后续步骤",
        },
        OpenSettingsTitle => "pawsh.ai.open_settings.title" {
            en: "AI: Open AI Assistant Settings",
            zh_cn: "AI：打开 AI 助手设置",
        },
        OpenSettingsDesc => "pawsh.ai.open_settings.desc" {
            en: "Configure BYOK provider profiles, OS Keychain API keys, and safety controls",
            zh_cn: "配置 BYOK 服务商、系统凭据库密钥及敏感信息脱敏与安全选项",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = AiKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = AiKey::BUNDLE_ZH_CN;
pub const BUNDLES: &[TranslationBundle] = &[
    AiKey::BUNDLE_EN,
    AiKey::BUNDLE_ZH_CN,
    crate::agent::AiAgentKey::BUNDLE_EN,
    crate::agent::AiAgentKey::BUNDLE_ZH_CN,
    AiCmdKey::BUNDLE_EN,
    AiCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_and_zh_cn_translations_have_strict_key_parity_and_no_empty_values() {
        pawsh_core::assert_catalog_valid!(AiKey);
        pawsh_core::assert_catalog_valid!(AiCmdKey);
    }
}
