//! Crisp embedded Lucide-style vector SVG icon catalog for Pawsh.
//!
//! Preserves all 42 embedded icons including [`IconName::Pawsh`] (`"icons/pawsh.svg"`).
//! Plugins can also render dynamic SVG paths registered via [`crate::PawshAssets`] using
//! [`render_icon_path`].

use gpui_kit::{Hsla, SharedString, Styled, Svg, px, svg};

/// Small auxiliary badge / micro-button icon size (`14px`).
pub const ICON_SM: f32 = 14.0;
/// Standard inline control / list row icon size (`15px`).
pub const ICON_INLINE: f32 = 15.0;
/// Standard titlebar & toolbar button icon size (`16px`).
pub const ICON_TOOLBAR: f32 = 16.0;
/// Prominent toolbar / modal header icon size (`17px`).
pub const ICON_TOOLBAR_LG: f32 = 17.0;
/// Section / dialog badge icon size (`18px`).
pub const ICON_SECTION: f32 = 18.0;
/// Empty-state illustration icon size (`22px`).
pub const ICON_EMPTY: f32 = 22.0;

/// Complete embedded vector icon catalog shared across core chrome and built-in plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconName {
    Pawsh,
    Terminal,
    Server,
    Plus,
    Close,
    Search,
    Sidebar,
    SplitHorizontal,
    SplitVertical,
    Settings,
    Sliders,
    Palette,
    Sparkles,
    Command,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    Check,
    Copy,
    Download,
    RotateCcw,
    Trash,
    Edit,
    Star,
    ShieldAlert,
    Key,
    Lock,
    Eye,
    EyeOff,
    Maximize,
    Restore,
    Minimize,
    Type,
    ArrowUp,
    ArrowDown,
    RefreshCw,
    Layers,
    Wifi,
    Zap,
    Folder,
    Globe,
}

impl IconName {
    /// Complete ordered list of all 42 embedded icons.
    pub const ALL: [Self; 42] = [
        Self::Pawsh,
        Self::Terminal,
        Self::Server,
        Self::Plus,
        Self::Close,
        Self::Search,
        Self::Sidebar,
        Self::SplitHorizontal,
        Self::SplitVertical,
        Self::Settings,
        Self::Sliders,
        Self::Palette,
        Self::Sparkles,
        Self::Command,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ChevronDown,
        Self::ChevronUp,
        Self::Check,
        Self::Copy,
        Self::Download,
        Self::RotateCcw,
        Self::Trash,
        Self::Edit,
        Self::Star,
        Self::ShieldAlert,
        Self::Key,
        Self::Lock,
        Self::Eye,
        Self::EyeOff,
        Self::Maximize,
        Self::Restore,
        Self::Minimize,
        Self::Type,
        Self::ArrowUp,
        Self::ArrowDown,
        Self::RefreshCw,
        Self::Layers,
        Self::Wifi,
        Self::Zap,
        Self::Folder,
        Self::Globe,
    ];

    /// Asset path registered in [`crate::assets::PawshAssets`].
    pub const fn asset_path(self) -> &'static str {
        match self {
            Self::Pawsh => "icons/pawsh.svg",
            Self::Terminal => "icons/terminal.svg",
            Self::Server => "icons/server.svg",
            Self::Plus => "icons/plus.svg",
            Self::Close => "icons/close.svg",
            Self::Search => "icons/search.svg",
            Self::Sidebar => "icons/sidebar.svg",
            Self::SplitHorizontal => "icons/split-horizontal.svg",
            Self::SplitVertical => "icons/split-vertical.svg",
            Self::Settings => "icons/settings.svg",
            Self::Sliders => "icons/sliders.svg",
            Self::Palette => "icons/palette.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::Command => "icons/command.svg",
            Self::ChevronLeft => "icons/chevron-left.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronUp => "icons/chevron-up.svg",
            Self::Check => "icons/check.svg",
            Self::Copy => "icons/copy.svg",
            Self::Download => "icons/download.svg",
            Self::RotateCcw => "icons/rotate-ccw.svg",
            Self::Trash => "icons/trash.svg",
            Self::Edit => "icons/edit.svg",
            Self::Star => "icons/star.svg",
            Self::ShieldAlert => "icons/shield-alert.svg",
            Self::Key => "icons/key.svg",
            Self::Lock => "icons/lock.svg",
            Self::Eye => "icons/eye.svg",
            Self::EyeOff => "icons/eye-off.svg",
            Self::Maximize => "icons/maximize.svg",
            Self::Restore => "icons/restore.svg",
            Self::Minimize => "icons/minimize.svg",
            Self::Type => "icons/type.svg",
            Self::ArrowUp => "icons/arrow-up.svg",
            Self::ArrowDown => "icons/arrow-down.svg",
            Self::RefreshCw => "icons/refresh-cw.svg",
            Self::Layers => "icons/layers.svg",
            Self::Wifi => "icons/wifi.svg",
            Self::Zap => "icons/zap.svg",
            Self::Folder => "icons/folder.svg",
            Self::Globe => "icons/globe.svg",
        }
    }

    /// Resolves an embedded asset path back to its [`IconName`].
    pub fn from_asset_path(path: &str) -> Option<Self> {
        let normalized = path.trim_start_matches('/');
        match normalized {
            "icons/pawsh.svg" => Some(Self::Pawsh),
            "icons/terminal.svg" => Some(Self::Terminal),
            "icons/server.svg" => Some(Self::Server),
            "icons/plus.svg" => Some(Self::Plus),
            "icons/close.svg" => Some(Self::Close),
            "icons/search.svg" => Some(Self::Search),
            "icons/sidebar.svg" => Some(Self::Sidebar),
            "icons/split-horizontal.svg" => Some(Self::SplitHorizontal),
            "icons/split-vertical.svg" => Some(Self::SplitVertical),
            "icons/settings.svg" => Some(Self::Settings),
            "icons/sliders.svg" => Some(Self::Sliders),
            "icons/palette.svg" => Some(Self::Palette),
            "icons/sparkles.svg" => Some(Self::Sparkles),
            "icons/command.svg" => Some(Self::Command),
            "icons/chevron-left.svg" => Some(Self::ChevronLeft),
            "icons/chevron-right.svg" => Some(Self::ChevronRight),
            "icons/chevron-down.svg" => Some(Self::ChevronDown),
            "icons/chevron-up.svg" => Some(Self::ChevronUp),
            "icons/check.svg" => Some(Self::Check),
            "icons/copy.svg" => Some(Self::Copy),
            "icons/download.svg" => Some(Self::Download),
            "icons/rotate-ccw.svg" => Some(Self::RotateCcw),
            "icons/trash.svg" => Some(Self::Trash),
            "icons/edit.svg" => Some(Self::Edit),
            "icons/star.svg" => Some(Self::Star),
            "icons/shield-alert.svg" => Some(Self::ShieldAlert),
            "icons/key.svg" => Some(Self::Key),
            "icons/lock.svg" => Some(Self::Lock),
            "icons/eye.svg" => Some(Self::Eye),
            "icons/eye-off.svg" => Some(Self::EyeOff),
            "icons/maximize.svg" => Some(Self::Maximize),
            "icons/restore.svg" => Some(Self::Restore),
            "icons/minimize.svg" => Some(Self::Minimize),
            "icons/type.svg" => Some(Self::Type),
            "icons/arrow-up.svg" => Some(Self::ArrowUp),
            "icons/arrow-down.svg" => Some(Self::ArrowDown),
            "icons/refresh-cw.svg" => Some(Self::RefreshCw),
            "icons/layers.svg" => Some(Self::Layers),
            "icons/wifi.svg" => Some(Self::Wifi),
            "icons/zap.svg" => Some(Self::Zap),
            "icons/folder.svg" => Some(Self::Folder),
            "icons/globe.svg" => Some(Self::Globe),
            _ => None,
        }
    }

    /// Returns static embedded SVG XML bytes (`24x24` Lucide-style stroke icons).
    pub const fn svg_bytes(self) -> &'static [u8] {
        match self {
            Self::Pawsh => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 14.5l1.7-5.7c.3-.9 1.4-1.1 2-.4l2.9 3.3c1.4.3 2.7.9 3.8 1.8l3.8-1.5c.9-.3 1.7.5 1.4 1.4l-1.9 5.3c-.2.8-.6 1.6-1.1 2.3"/><circle cx="6.2" cy="15.4" r="1.2" fill="#000000" stroke="none"/><circle cx="10.8" cy="17.8" r="1.2" fill="#000000" stroke="none"/><polyline points="13.2 4.2 16.4 6.8 13.2 9.4"/><line x1="17.4" y1="9.8" x2="21.2" y2="9.8"/></svg>"##,
            Self::Terminal => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>"##,
            Self::Server => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/></svg>"##,
            Self::Plus => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="M12 5v14"/></svg>"##,
            Self::Close => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"##,
            Self::Search => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/></svg>"##,
            Self::Sidebar => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/></svg>"##,
            Self::SplitHorizontal => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/></svg>"##,
            Self::SplitVertical => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 12h18"/></svg>"##,
            Self::Settings => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/></svg>"##,
            Self::Sliders => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/></svg>"##,
            Self::Palette => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r=".5" fill="#000000"/><circle cx="17.5" cy="10.5" r=".5" fill="#000000"/><circle cx="8.5" cy="7.5" r=".5" fill="#000000"/><circle cx="6.5" cy="12.5" r=".5" fill="#000000"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/></svg>"##,
            Self::Sparkles => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/><path d="M20 3v4"/><path d="M22 5h-4"/></svg>"##,
            Self::Command => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3"/></svg>"##,
            Self::ChevronLeft => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"##,
            Self::ChevronRight => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"##,
            Self::ChevronDown => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"##,
            Self::ChevronUp => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>"##,
            Self::Check => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>"##,
            Self::Copy => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>"##,
            Self::Download => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/></svg>"##,
            Self::RotateCcw => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></svg>"##,
            Self::Trash => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/><line x1="10" x2="10" y1="11" y2="17"/><line x1="14" x2="14" y1="11" y2="17"/></svg>"##,
            Self::Edit => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h9"/><path d="M16.376 3.622a1 1 0 0 1 3.002 3.002L7.368 18.635a2 2 0 0 1-.855.506l-2.872.838a.5.5 0 0 1-.62-.62l.838-2.872a2 2 0 0 1 .506-.854z"/></svg>"##,
            Self::Star => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/></svg>"##,
            Self::ShieldAlert => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="M12 8v4"/><path d="M12 16h.01"/></svg>"##,
            Self::Key => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="7.5" cy="15.5" r="5.5"/><path d="m21 2-9.6 9.6"/><path d="m15.5 7.5 3 3L22 7l-3-3"/></svg>"##,
            Self::Lock => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>"##,
            Self::Eye => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/></svg>"##,
            Self::EyeOff => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/></svg>"##,
            Self::Maximize => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" x2="14" y1="3" y2="10"/><line x1="3" x2="10" y1="21" y2="14"/></svg>"##,
            Self::Restore => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><rect width="12" height="12" x="4" y="8" rx="1.5"/><path d="M8 8V6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-2"/></svg>"##,
            Self::Minimize => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></svg>"##,
            Self::Type => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/></svg>"##,
            Self::ArrowUp => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12 7-7 7 7"/><path d="M12 19V5"/></svg>"##,
            Self::ArrowDown => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="m19 12-7 7-7-7"/></svg>"##,
            Self::RefreshCw => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/></svg>"##,
            Self::Layers => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/></svg>"##,
            Self::Wifi => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M12 20h.01"/><path d="M2 8.82a15 15 0 0 1 20 0"/><path d="M5 12.859a10 10 0 0 1 14 0"/><path d="M8.5 16.429a5 5 0 0 1 7 0"/></svg>"##,
            Self::Zap => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/></svg>"##,
            Self::Folder => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>"##,
            Self::Globe => br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/></svg>"##,
        }
    }
}

impl From<IconName> for pawsh_components::IconSource {
    #[inline]
    fn from(name: IconName) -> Self {
        Self::new(name.asset_path())
    }
}

/// Renders an embedded vector SVG icon sized to `size_px × size_px` and tinted with `color`.
#[inline]
pub fn render_icon(name: IconName, size_px: f32, color: Hsla) -> Svg {
    render_icon_path(name.asset_path(), size_px, color)
}

/// Renders an embedded or plugin-registered SVG icon by asset path.
#[inline]
pub fn render_icon_path(path: impl Into<SharedString>, size_px: f32, color: Hsla) -> Svg {
    svg()
        .path(path.into())
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_icons_have_unique_asset_paths_and_roundtrip() {
        let mut seen = HashSet::new();
        for icon in IconName::ALL {
            let path = icon.asset_path();
            assert!(seen.insert(path), "duplicate icon path: {path}");
            assert_eq!(IconName::from_asset_path(path), Some(icon));
        }
        assert_eq!(seen.len(), 42);
        assert_eq!(IconName::Pawsh.asset_path(), "icons/pawsh.svg");
        assert_eq!(IconName::Globe.asset_path(), "icons/globe.svg");
        assert_eq!(
            pawsh_components::IconSource::from(IconName::Check).as_str(),
            "icons/check.svg"
        );
    }
}
