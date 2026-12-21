//! Unified, lock-free internationalization (i18n) registry supporting English (`en`) and
//! Simplified Chinese (`zh-CN`) across Core and all Pawsh plugins.
//!
//! Reads execute against an immutable [`I18nSnapshot`] swapped atomically via [`ArcSwap`],
//! providing zero-allocation lookups for static `&'static str` translation entries with
//! deterministic fallback (`active locale -> English -> raw key`).

use crate::id::PluginId;
use arc_swap::ArcSwap;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use std::sync::{Arc, OnceLock};
use thiserror::Error;

/// Supported UI locales in Pawsh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    #[serde(rename = "en", alias = "en-US", alias = "en_US")]
    En,
    #[serde(
        rename = "zh-CN",
        alias = "zh_CN",
        alias = "zh",
        alias = "zh-Hans",
        alias = "zh-cn"
    )]
    ZhCn,
}

impl Locale {
    /// Ordered list of all supported UI locales.
    pub const ALL: [Self; 2] = [Self::En, Self::ZhCn];

    /// Canonical BCP-47 locale tag (`"en"` or `"zh-CN"`).
    #[inline]
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    /// Endonym shown in the language selector UI.
    #[inline]
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::ZhCn => "简体中文",
        }
    }

    /// Leniently parses a locale string (e.g. `"en"`, `"en_US.UTF-8"`, `"zh-CN"`, `"zh_CN"`, `"zh-Hans"`).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Strip encoding/modifier suffixes such as `.UTF-8` or `@euro`.
        let base = trimmed
            .split(['.', '@'])
            .next()
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
        let normalized = base.replace('_', "-");
        if normalized == "en" || normalized.starts_with("en-") {
            Some(Self::En)
        } else if normalized == "zh" || normalized.starts_with("zh-") {
            Some(Self::ZhCn)
        } else {
            None
        }
    }

    /// Best-effort OS / environment locale detection, falling back cleanly to [`Locale::En`].
    pub fn detect_system() -> Self {
        for var in ["PAWSH_LOCALE", "LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var)
                && let Some(locale) = Self::parse(&val)
            {
                return locale;
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(locale) = detect_windows_system_locale() {
                return locale;
            }
        }
        Self::En
    }
}

#[cfg(target_os = "windows")]
fn detect_windows_system_locale() -> Option<Locale> {
    const MUI_LANGUAGE_NAME: u32 = 0x8;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
        fn GetUserPreferredUILanguages(
            dw_flags: u32,
            pul_num_languages: *mut u32,
            pwsz_languages_buffer: *mut u16,
            pcch_languages_buffer: *mut u32,
        ) -> i32;
    }

    // Honor explicit Windows locale env hints first (e.g. tests or launcher overrides).
    for var in ["LANGUAGE", "VSLANG"] {
        if let Ok(val) = std::env::var(var) {
            if val == "2052" || val.eq_ignore_ascii_case("zh-cn") {
                return Some(Locale::ZhCn);
            }
            if let Some(loc) = Locale::parse(&val) {
                return Some(loc);
            }
        }
    }

    // SAFETY: `GetUserDefaultUILanguage` takes no pointers and always succeeds.
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    if let Some(loc) = parse_windows_lang_id(lang_id) {
        return Some(loc);
    }

    // Fallback: inspect the ordered MUI preferred UI language multi-string list.
    let mut num_langs: u32 = 0;
    let mut buf_len: u32 = 0;
    // SAFETY: Null buffer queries the required UTF-16 code-unit length into `buf_len`.
    let ok = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &raw mut num_langs,
            std::ptr::null_mut(),
            &raw mut buf_len,
        )
    };
    if ok != 0 && buf_len > 0 {
        let mut buf = vec![0u16; buf_len as usize];
        // SAFETY: `buf` has capacity `buf_len` UTF-16 code units as reported above.
        let ok = unsafe {
            GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &raw mut num_langs,
                buf.as_mut_ptr(),
                &raw mut buf_len,
            )
        };
        if ok != 0 {
            let valid_len = (buf_len as usize).min(buf.len());
            if let Some(loc) = parse_windows_ui_languages(&buf[..valid_len]) {
                return Some(loc);
            }
        }
    }

    None
}

/// Maps a Win32 `LANGID` primary language sub-field (`lang_id & 0x03FF`) to a supported [`Locale`].
#[cfg(any(target_os = "windows", test))]
fn parse_windows_lang_id(lang_id: u16) -> Option<Locale> {
    match lang_id & 0x03FF {
        0x04 => Some(Locale::ZhCn), // LANG_CHINESE (zh-CN, zh-SG, zh-TW, zh-HK, ...)
        0x09 => Some(Locale::En),   // LANG_ENGLISH (en-US, en-GB, ...)
        _ => None,
    }
}

/// Parses a Win32 double-NUL-terminated UTF-16 `MUI_LANGUAGE_NAME` multi-string buffer.
#[cfg(any(target_os = "windows", test))]
fn parse_windows_ui_languages(multi_sz: &[u16]) -> Option<Locale> {
    for slice in multi_sz.split(|&ch| ch == 0) {
        if slice.is_empty() {
            break;
        }
        let tag = String::from_utf16_lossy(slice);
        if let Some(loc) = Locale::parse(&tag) {
            return Some(loc);
        }
    }
    None
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Errors produced when validating or registering dynamic translation bundles.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum I18nError {
    #[error("translation key must not be empty")]
    EmptyKey,
    #[error("translation namespace contains invalid whitespace: '{0}'")]
    InvalidNamespace(String),
}

/// Zero-allocation static translation bundle contributed by Core or any plugin.
///
/// Keys are indexed as `"<namespace>.<entry_key>"` when `namespace` is non-empty and
/// `entry_key` does not already begin with `"<namespace>."`, or verbatim as `entry_key`
/// when `namespace` is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranslationBundle {
    pub namespace: &'static str,
    pub locale: Locale,
    pub entries: &'static [(&'static str, &'static str)],
}

impl TranslationBundle {
    pub const fn new(
        namespace: &'static str,
        locale: Locale,
        entries: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            namespace,
            locale,
            entries,
        }
    }
}

/// Immutable, lock-free snapshot of merged translation tables across Core and all active plugins.
#[derive(Clone, Debug)]
pub struct I18nSnapshot {
    locale: Locale,
    revision: u64,
    en: FxHashMap<Cow<'static, str>, Cow<'static, str>>,
    zh_cn: FxHashMap<Cow<'static, str>, Cow<'static, str>>,
}

impl I18nSnapshot {
    /// Active UI locale represented by this snapshot.
    #[inline]
    pub const fn locale(&self) -> Locale {
        self.locale
    }

    /// Monotonic revision counter bumped on every locale switch or bundle registration change.
    #[inline]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Total number of English fallback keys currently indexed.
    #[inline]
    pub fn en_key_count(&self) -> usize {
        self.en.len()
    }

    /// Total number of Chinese (`zh-CN`) keys currently indexed.
    #[inline]
    pub fn zh_cn_key_count(&self) -> usize {
        self.zh_cn.len()
    }

    /// Looks up `key` in `locale` without fallback.
    #[inline]
    pub fn get_exact(&self, locale: Locale, key: &str) -> Option<&str> {
        let map = match locale {
            Locale::En => &self.en,
            Locale::ZhCn => &self.zh_cn,
        };
        map.get(key).map(Cow::as_ref)
    }

    /// Looks up `key` with `active_locale -> Locale::En` fallback, returning a borrowed entry
    /// with zero allocation when backed by a static [`TranslationBundle`].
    #[inline]
    pub fn get_cow(&self, key: &str) -> Option<Cow<'static, str>> {
        if self.locale != Locale::En
            && let Some(val) = self.zh_cn.get(key)
        {
            return Some(val.clone());
        }
        self.en.get(key).cloned()
    }

    /// Resolves `key` using `active_locale -> Locale::En -> key` fallback with zero heap allocation.
    #[inline]
    pub fn t<'a>(&'a self, key: &'a str) -> Cow<'a, str> {
        if self.locale != Locale::En
            && let Some(val) = self.zh_cn.get(key)
        {
            return Cow::Borrowed(val.as_ref());
        }
        if let Some(val) = self.en.get(key) {
            return Cow::Borrowed(val.as_ref());
        }
        Cow::Borrowed(key)
    }

    /// Resolves a `'static` key with zero heap allocation even on fallback.
    #[inline]
    pub fn t_static(&self, key: &'static str) -> Cow<'static, str> {
        self.get_cow(key).unwrap_or(Cow::Borrowed(key))
    }

    /// Resolves `key` and interpolates `{name}` placeholders using `args`.
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        let template = self.t(key);
        interpolate_template(&template, args)
    }
}

/// Single-pass `{name}` placeholder interpolator preserving unknown placeholders verbatim.
pub fn interpolate_template(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len() + args.len() * 8);
    let bytes = template.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'{'
            && let Some(rel_close) = template[idx + 1..].find('}')
        {
            let name = &template[idx + 1..idx + 1 + rel_close];
            if let Some((_, val)) = args.iter().find(|&&(k, _)| k == name) {
                out.push_str(val);
                idx += rel_close + 2;
                continue;
            }
        }
        let ch = template[idx..]
            .chars()
            .next()
            .expect("valid utf-8 boundary");
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

#[derive(Clone, Debug)]
struct OwnedBundle {
    locale: Locale,
    entries: Vec<(Cow<'static, str>, Cow<'static, str>)>,
}

struct RegistryInner {
    locale: Locale,
    revision: u64,
    /// Ordered owner list to guarantee deterministic override precedence across rebuilds.
    owner_order: Vec<PluginId>,
    bundles_by_owner: FxHashMap<PluginId, Vec<OwnedBundle>>,
}

impl RegistryInner {
    fn build_snapshot(&self) -> Arc<I18nSnapshot> {
        let mut en: FxHashMap<Cow<'static, str>, Cow<'static, str>> = FxHashMap::default();
        let mut zh_cn: FxHashMap<Cow<'static, str>, Cow<'static, str>> = FxHashMap::default();

        for owner in &self.owner_order {
            if let Some(list) = self.bundles_by_owner.get(owner) {
                for bundle in list {
                    let target = match bundle.locale {
                        Locale::En => &mut en,
                        Locale::ZhCn => &mut zh_cn,
                    };
                    for (k, v) in &bundle.entries {
                        target.insert(k.clone(), v.clone());
                    }
                }
            }
        }

        Arc::new(I18nSnapshot {
            locale: self.locale,
            revision: self.revision,
            en,
            zh_cn,
        })
    }
}

/// Thread-safe, lock-free-read translation registry shared by Core and all plugins.
pub struct I18nRegistry {
    inner: RwLock<RegistryInner>,
    snapshot: ArcSwap<I18nSnapshot>,
}

impl Default for I18nRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for I18nRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let snap = self.snapshot.load();
        f.debug_struct("I18nRegistry")
            .field("locale", &snap.locale)
            .field("revision", &snap.revision)
            .field("en_keys", &snap.en.len())
            .field("zh_cn_keys", &snap.zh_cn.len())
            .finish_non_exhaustive()
    }
}

impl I18nRegistry {
    /// Creates an empty registry initialized to [`Locale::En`].
    pub fn new() -> Self {
        Self::with_locale(Locale::En)
    }

    /// Creates an empty registry initialized to `locale`.
    pub fn with_locale(locale: Locale) -> Self {
        let inner = RegistryInner {
            locale,
            revision: 1,
            owner_order: Vec::new(),
            bundles_by_owner: FxHashMap::default(),
        };
        let initial = inner.build_snapshot();
        Self {
            inner: RwLock::new(inner),
            snapshot: ArcSwap::new(initial),
        }
    }

    /// Creates a registry pre-populated with Pawsh's built-in Core `en` & `zh-CN` bundles.
    pub fn with_core_bundles(locale: Locale) -> Self {
        let reg = Self::with_locale(locale);
        reg.register_bundles(&PluginId::new("pawsh.core"), CORE_BUNDLES);
        reg
    }

    /// Returns the currently active UI locale (lock-free).
    #[inline]
    pub fn locale(&self) -> Locale {
        self.snapshot.load().locale
    }

    /// Returns the current snapshot revision (lock-free).
    #[inline]
    pub fn revision(&self) -> u64 {
        self.snapshot.load().revision
    }

    /// Switches the active UI locale atomically and returns the new revision.
    pub fn set_locale(&self, locale: Locale) -> u64 {
        let mut guard = self.inner.write();
        if guard.locale == locale {
            return guard.revision;
        }
        guard.locale = locale;
        guard.revision = guard.revision.saturating_add(1);
        let snap = guard.build_snapshot();
        let rev = guard.revision;
        self.snapshot.store(snap);
        rev
    }

    /// Returns a lock-free `Arc<I18nSnapshot>` for zero-contention rendering.
    #[inline]
    pub fn snapshot(&self) -> Arc<I18nSnapshot> {
        self.snapshot.load_full()
    }

    /// Registers one or more static [`TranslationBundle`]s owned by `owner`.
    pub fn register_bundles(&self, owner: &PluginId, bundles: &[TranslationBundle]) {
        if bundles.is_empty() {
            return;
        }
        let mut guard = self.inner.write();
        if !guard.bundles_by_owner.contains_key(owner) {
            guard.owner_order.push(owner.clone());
        }
        let owner_list = guard.bundles_by_owner.entry(owner.clone()).or_default();
        for bundle in bundles {
            let mut entries = Vec::with_capacity(bundle.entries.len());
            for &(raw_key, val) in bundle.entries {
                if raw_key.is_empty() {
                    continue;
                }
                let full_key = qualify_static_key(bundle.namespace, raw_key);
                entries.push((full_key, Cow::Borrowed(val)));
            }
            owner_list.push(OwnedBundle {
                locale: bundle.locale,
                entries,
            });
        }
        guard.revision = guard.revision.saturating_add(1);
        let snap = guard.build_snapshot();
        self.snapshot.store(snap);
    }

    /// Registers dynamic owned key/value translations for `owner` and `locale`.
    pub fn register_dynamic_bundle<I>(
        &self,
        owner: &PluginId,
        locale: Locale,
        namespace: &str,
        entries: I,
    ) -> Result<(), I18nError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        if namespace.chars().any(char::is_whitespace) {
            return Err(I18nError::InvalidNamespace(namespace.to_string()));
        }
        let mut collected = Vec::new();
        for (raw_key, val) in entries {
            if raw_key.trim().is_empty() {
                return Err(I18nError::EmptyKey);
            }
            let full_key = if namespace.is_empty()
                || raw_key
                    .strip_prefix(namespace)
                    .is_some_and(|rest| rest.starts_with('.'))
            {
                Cow::Owned(raw_key)
            } else {
                Cow::Owned(format!("{namespace}.{raw_key}"))
            };
            collected.push((full_key, Cow::Owned(val)));
        }

        let mut guard = self.inner.write();
        if !guard.bundles_by_owner.contains_key(owner) {
            guard.owner_order.push(owner.clone());
        }
        guard
            .bundles_by_owner
            .entry(owner.clone())
            .or_default()
            .push(OwnedBundle {
                locale,
                entries: collected,
            });
        guard.revision = guard.revision.saturating_add(1);
        let snap = guard.build_snapshot();
        self.snapshot.store(snap);
        Ok(())
    }

    /// Purges 100% of translation bundles owned by `owner` (called on plugin deactivation).
    pub fn unregister_owner(&self, owner: &PluginId) {
        let mut guard = self.inner.write();
        if guard.bundles_by_owner.remove(owner).is_none() {
            return;
        }
        guard.owner_order.retain(|id| id != owner);
        guard.revision = guard.revision.saturating_add(1);
        let snap = guard.build_snapshot();
        self.snapshot.store(snap);
    }

    /// Lock-free translation lookup (`active -> En -> key`).
    ///
    /// Returns `Cow::Borrowed(&'static str)` with **zero heap allocation** for all static bundle hits.
    #[inline]
    pub fn t(&self, key: &str) -> Cow<'static, str> {
        let guard = self.snapshot.load();
        guard
            .get_cow(key)
            .unwrap_or_else(|| Cow::Owned(key.to_string()))
    }

    /// Lock-free translation lookup for `'static` keys with **zero heap allocation** on both hit and miss.
    #[inline]
    pub fn t_static(&self, key: &'static str) -> Cow<'static, str> {
        let guard = self.snapshot.load();
        guard.t_static(key)
    }

    /// Lock-free formatted translation lookup interpolating `{name}` placeholders.
    #[inline]
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        let guard = self.snapshot.load();
        guard.t_args(key, args)
    }
}

#[inline]
fn qualify_static_key(namespace: &'static str, raw_key: &'static str) -> Cow<'static, str> {
    if namespace.is_empty() {
        return Cow::Borrowed(raw_key);
    }
    if raw_key
        .strip_prefix(namespace)
        .is_some_and(|rest| rest.starts_with('.'))
    {
        Cow::Borrowed(raw_key)
    } else {
        Cow::Owned(format!("{namespace}.{raw_key}"))
    }
}

fn global_i18n_cell() -> &'static Arc<I18nRegistry> {
    static GLOBAL: OnceLock<Arc<I18nRegistry>> = OnceLock::new();
    GLOBAL.get_or_init(|| Arc::new(I18nRegistry::with_core_bundles(Locale::En)))
}

/// Global process-wide [`I18nRegistry`] pre-loaded with Core `en` and `zh-CN` bundles.
pub fn global_i18n() -> &'static I18nRegistry {
    global_i18n_cell().as_ref()
}

/// Clones the shared `Arc<I18nRegistry>` backing [`global_i18n`] (e.g. for `PluginHost::with_i18n`).
pub fn global_i18n_arc() -> Arc<I18nRegistry> {
    Arc::clone(global_i18n_cell())
}

/// Convenience lock-free lookup against [`global_i18n`].
#[inline]
pub fn t(key: &str) -> Cow<'static, str> {
    global_i18n().t(key)
}

/// Convenience zero-alloc lookup for `'static` keys against [`global_i18n`].
#[inline]
pub fn t_static(key: &'static str) -> Cow<'static, str> {
    global_i18n().t_static(key)
}

/// Convenience formatted lookup against [`global_i18n`].
#[inline]
pub fn t_args(key: &str, args: &[(&str, &str)]) -> String {
    global_i18n().t_args(key, args)
}

/// Returns the active global UI locale.
#[inline]
pub fn current_locale() -> Locale {
    global_i18n().locale()
}

/// Updates the global UI locale live.
#[inline]
pub fn set_global_locale(locale: Locale) -> u64 {
    global_i18n().set_locale(locale)
}

/// Built-in Core English (`en`) translation bundle.
pub const CORE_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "core",
    Locale::En,
    &[
        ("preferences", "Preferences"),
        ("tab.terminal", "Terminal"),
        ("tab.plugins", "Plugins"),
        ("language", "Language"),
        ("language.follow_system", "Follow System"),
        ("cursor.style", "Cursor Style"),
        ("cursor.blink_style", "Cursor Blink Style"),
        ("cursor.blink.solid", "Solid"),
        ("cursor.blink.step_blink", "Blink"),
        ("cursor.blink.smooth_fade", "Fade"),
        ("cursor.blink.pulse", "Pulse"),
        ("cursor.blink_rate", "Blink Rate"),
        ("logging.title", "Application Logging"),
        ("logging.level", "Log Level"),
        ("logging.open_dir", "Open Logs Folder"),
        ("status.connected", "Connected"),
        ("status.connecting", "Connecting…"),
        ("status.authenticating", "Authenticating…"),
        ("status.reconnecting", "Reconnecting (#{attempt})…"),
        ("status.disconnected", "Disconnected"),
        ("status.error", "Error · {message}"),
        ("plugins.enable_all", "Enable All"),
        ("plugins.disable_all", "Disable All (Core Only)"),
        ("plugins.active", "Active"),
        ("plugins.disabled", "Disabled"),
        ("plugins.faulted", "Faulted"),
        ("action.new_tab", "New Local Terminal Tab"),
        ("action.new_window", "New Window"),
        ("action.close", "Close"),
        ("action.close_tab", "Close Current Tab"),
        ("action.clear_scrollback", "Clear Scrollback"),
        ("action.copy", "Copy"),
        ("action.paste", "Paste"),
        ("action.cancel", "Cancel"),
        ("action.save", "Save"),
        ("action.reset", "Reset"),
        ("vi.mode", "Copy / Vi Mode"),
        ("vi.visual_char", "Visual"),
        ("vi.visual_line", "Visual Line"),
        ("vi.visual_block", "Visual Block"),
        ("vi.yanked", "Copied selection"),
        ("hints.title", "Quick Select Hints"),
        (
            "clipboard.read_prompt",
            "Allow terminal program to read clipboard?",
        ),
        ("progress.hidden", "Idle"),
        ("progress.normal", "In Progress"),
        ("progress.error", "Error"),
        ("progress.indeterminate", "Working…"),
        ("progress.paused", "Paused"),
        ("layout.equalize", "Equalize Split Panes"),
        ("layout.swap_panes", "Swap Panes"),
        ("layout.break_pane", "Break Pane to New Tab"),
    ],
);

/// Built-in Core Simplified Chinese (`zh-CN`) translation bundle.
pub const CORE_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "core",
    Locale::ZhCn,
    &[
        ("preferences", "偏好设置"),
        ("tab.terminal", "终端"),
        ("tab.plugins", "插件"),
        ("language", "界面语言"),
        ("language.follow_system", "跟随系统"),
        ("cursor.style", "光标样式"),
        ("cursor.blink_style", "光标闪烁模式"),
        ("cursor.blink.solid", "常亮"),
        ("cursor.blink.step_blink", "闪烁"),
        ("cursor.blink.smooth_fade", "平滑淡入淡出"),
        ("cursor.blink.pulse", "呼吸脉冲"),
        ("cursor.blink_rate", "闪烁频率"),
        ("logging.title", "应用日志"),
        ("logging.level", "日志级别"),
        ("logging.open_dir", "打开日志目录"),
        ("status.connected", "已连接"),
        ("status.connecting", "正在连接…"),
        ("status.authenticating", "正在认证…"),
        ("status.reconnecting", "正在重连 (#{attempt})…"),
        ("status.disconnected", "已断开"),
        ("status.error", "错误 · {message}"),
        ("plugins.enable_all", "全部启用"),
        ("plugins.disable_all", "全部禁用（纯核心模式）"),
        ("plugins.active", "已启用"),
        ("plugins.disabled", "已禁用"),
        ("plugins.faulted", "异常"),
        ("action.new_tab", "新建本地终端标签页"),
        ("action.new_window", "新建窗口"),
        ("action.close", "关闭"),
        ("action.close_tab", "关闭当前标签页"),
        ("action.clear_scrollback", "清空回滚缓冲区"),
        ("action.copy", "复制"),
        ("action.paste", "粘贴"),
        ("action.cancel", "取消"),
        ("action.save", "保存"),
        ("action.reset", "重置"),
        ("vi.mode", "复制 / Vi 模式"),
        ("vi.visual_char", "字符选择"),
        ("vi.visual_line", "行选择"),
        ("vi.visual_block", "块选择"),
        ("vi.yanked", "已复制选区"),
        ("hints.title", "快速选择提示"),
        ("clipboard.read_prompt", "是否允许终端程序读取剪贴板？"),
        ("progress.hidden", "空闲"),
        ("progress.normal", "进行中"),
        ("progress.error", "错误"),
        ("progress.indeterminate", "处理中…"),
        ("progress.paused", "已暂停"),
        ("layout.equalize", "均分分屏窗格"),
        ("layout.swap_panes", "交换窗格"),
        ("layout.break_pane", "将窗格拆分为新标签页"),
    ],
);

/// Combined Core built-in bundles (`en` + `zh-CN`).
pub const CORE_BUNDLES: &[TranslationBundle] = &[CORE_BUNDLE_EN, CORE_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO_EN: TranslationBundle = TranslationBundle::new(
        "demo",
        Locale::En,
        &[
            ("title", "Demo Title"),
            ("only_en", "English Only"),
            ("greet", "Hello, {name}! ({count} items)"),
        ],
    );

    const DEMO_ZH: TranslationBundle = TranslationBundle::new(
        "demo",
        Locale::ZhCn,
        &[
            ("title", "示例标题"),
            ("greet", "你好，{name}！（共 {count} 项）"),
        ],
    );

    #[test]
    fn locale_parsing_and_serde_roundtrip() {
        assert_eq!(Locale::parse("en"), Some(Locale::En));
        assert_eq!(Locale::parse("en_US.UTF-8"), Some(Locale::En));
        assert_eq!(Locale::parse("zh-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh-Hans"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh-Hans-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("fr-FR"), None);
        assert_eq!(Locale::parse(""), None);

        assert_eq!(parse_windows_lang_id(0x0804), Some(Locale::ZhCn));
        assert_eq!(parse_windows_lang_id(0x0409), Some(Locale::En));
        assert_eq!(parse_windows_lang_id(0x0411), None);

        let zh_multi: Vec<u16> = "zh-CN\0en-US\0\0".encode_utf16().collect();
        assert_eq!(parse_windows_ui_languages(&zh_multi), Some(Locale::ZhCn));
        let fallback_multi: Vec<u16> = "fr-FR\0zh-Hans-CN\0\0".encode_utf16().collect();
        assert_eq!(
            parse_windows_ui_languages(&fallback_multi),
            Some(Locale::ZhCn)
        );
        let en_multi: Vec<u16> = "en-GB\0\0".encode_utf16().collect();
        assert_eq!(parse_windows_ui_languages(&en_multi), Some(Locale::En));

        let en_json = serde_json::to_string(&Locale::En).unwrap();
        let zh_json = serde_json::to_string(&Locale::ZhCn).unwrap();
        assert_eq!(en_json, "\"en\"");
        assert_eq!(zh_json, "\"zh-CN\"");
        assert_eq!(
            serde_json::from_str::<Locale>("\"zh_CN\"").unwrap(),
            Locale::ZhCn
        );
        assert_eq!(
            serde_json::from_str::<Locale>("\"zh\"").unwrap(),
            Locale::ZhCn
        );
    }

    #[test]
    fn registry_lookup_fallback_hot_swap_and_unregister() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        let owner = PluginId::new("test.demo");
        reg.register_bundles(&owner, &[DEMO_EN, DEMO_ZH]);

        assert_eq!(reg.t("core.preferences"), "Preferences");
        assert_eq!(reg.t("demo.title"), "Demo Title");
        assert_eq!(reg.t("demo.only_en"), "English Only");
        assert_eq!(
            reg.t_args("demo.greet", &[("name", "Pawsh"), ("count", "3")]),
            "Hello, Pawsh! (3 items)"
        );

        let rev_before = reg.revision();
        let rev_after = reg.set_locale(Locale::ZhCn);
        assert!(rev_after > rev_before);
        assert_eq!(reg.locale(), Locale::ZhCn);

        // Live switch to zh-CN
        assert_eq!(reg.t("core.preferences"), "偏好设置");
        assert_eq!(reg.t("demo.title"), "示例标题");
        // Missing zh-CN entry falls back cleanly to English
        assert_eq!(reg.t("demo.only_en"), "English Only");
        // Missing everywhere falls back to raw key
        assert_eq!(reg.t_static("missing.key"), "missing.key");
        assert_eq!(
            reg.t_args("demo.greet", &[("name", "Pawsh"), ("count", "3")]),
            "你好，Pawsh！（共 3 项）"
        );

        // Unregister purges plugin translations while retaining Core bundles
        reg.unregister_owner(&owner);
        assert_eq!(reg.t("demo.title"), "demo.title");
        assert_eq!(reg.t("core.preferences"), "偏好设置");
    }

    #[test]
    fn dynamic_bundle_validates_and_interpolates_unknown_placeholders_safely() {
        let reg = I18nRegistry::new();
        let owner = PluginId::new("dyn.plugin");
        assert_eq!(
            reg.register_dynamic_bundle(&owner, Locale::En, "bad ns", vec![]),
            Err(I18nError::InvalidNamespace("bad ns".to_string()))
        );
        assert_eq!(
            reg.register_dynamic_bundle(
                &owner,
                Locale::En,
                "dyn",
                vec![("   ".to_string(), "val".to_string())]
            ),
            Err(I18nError::EmptyKey)
        );

        reg.register_dynamic_bundle(
            &owner,
            Locale::En,
            "dyn",
            vec![("msg".to_string(), "Hello {user} {unknown}".to_string())],
        )
        .unwrap();
        assert_eq!(
            reg.t_args("dyn.msg", &[("user", "alice")]),
            "Hello alice {unknown}"
        );
    }
}
