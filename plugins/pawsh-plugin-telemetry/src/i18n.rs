//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.telemetry`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog TelemetryKey (namespace = "telemetry") {
        TabTitle => "tab.title" {
            en: "Telemetry",
            zh_cn: "系统监控",
        },
        HeaderTitle => "header.title" {
            en: "System Telemetry",
            zh_cn: "系统信息监控",
        },
        SectionDisplay => "section.display" {
            en: "Display & Layout",
            zh_cn: "显示与布局",
        },
        SectionMetrics => "section.metrics" {
            en: "Visible Metrics",
            zh_cn: "显示指标",
        },
        SectionSampling => "section.sampling" {
            en: "Refresh & Transport",
            zh_cn: "刷新与传输",
        },
        SectionLive => "section.live" {
            en: "Active Probe Snapshot",
            zh_cn: "当前采集状态",
        },
        ToggleEnabledTitle => "toggle.enabled.title" {
            en: "Show Telemetry Bar",
            zh_cn: "显示系统监控栏",
        },
        ToggleCpuTitle => "toggle.cpu.title" {
            en: "CPU Usage",
            zh_cn: "CPU 使用率",
        },
        ToggleMemTitle => "toggle.mem.title" {
            en: "Memory Usage",
            zh_cn: "内存占用",
        },
        ToggleNetTitle => "toggle.net.title" {
            en: "Network RX / TX",
            zh_cn: "网络收发速率",
        },
        ToggleCpuModelTitle => "toggle.cpu_model.title" {
            en: "CPU Model & Cores",
            zh_cn: "CPU 型号与核心数",
        },
        ToggleLoadUptimeTitle => "toggle.load_uptime.title" {
            en: "Load & Uptime",
            zh_cn: "负载与运行时间",
        },
        ToggleRemoteTitle => "toggle.remote.title" {
            en: "SSH Remote Telemetry",
            zh_cn: "SSH 远程主机监控",
        },
        ToggleRemoteDesc => "toggle.remote.desc" {
            en: "Polls via separate exec channel",
            zh_cn: "通过独立 exec 通道采集",
        },
        FieldPosition => "field.position" {
            en: "Bar Position",
            zh_cn: "停靠位置",
        },
        FieldStyle => "field.style" {
            en: "Display Style",
            zh_cn: "视觉样式",
        },
        FieldInterval => "field.interval" {
            en: "Refresh Interval",
            zh_cn: "刷新频率",
        },
        PositionTopBar => "position.top_bar" {
            en: "Top Bar",
            zh_cn: "顶部栏",
        },
        PositionBottomBar => "position.bottom_bar" {
            en: "Bottom Bar",
            zh_cn: "底部栏",
        },
        PositionStatusBar => "position.status_bar" {
            en: "Status Bar",
            zh_cn: "状态栏",
        },
        StyleCompact => "style.compact" {
            en: "Compact",
            zh_cn: "紧凑",
        },
        StyleBars => "style.bars" {
            en: "Bars",
            zh_cn: "进度条",
        },
        StyleDetailed => "style.detailed" {
            en: "Detailed",
            zh_cn: "详细",
        },
        StyleMinimal => "style.minimal" {
            en: "Minimal",
            zh_cn: "极简",
        },
        BadgeLocal => "badge.local" {
            en: "LOCAL",
            zh_cn: "本地",
        },
        BadgeSsh => "badge.ssh" {
            en: "SSH",
            zh_cn: "SSH",
        },
        MetricCpu => "metric.cpu" {
            en: "CPU",
            zh_cn: "CPU",
        },
        MetricMem => "metric.mem" {
            en: "MEM",
            zh_cn: "内存",
        },
        MetricLoad => "metric.load" {
            en: "LOAD",
            zh_cn: "负载",
        },
        MetricUp => "metric.up" {
            en: "UP",
            zh_cn: "运行",
        },
        MetricCores => "metric.cores" (fn metric_cores(count)) {
            en: "{count}C",
            zh_cn: "{count}核",
        },
        StatusCollecting => "status.collecting" {
            en: "Collecting telemetry…",
            zh_cn: "正在采集系统信息…",
        },
        StatusUnsupported => "status.unsupported" {
            en: "Telemetry unsupported on remote host",
            zh_cn: "远程主机不支持系统监控",
        },
        StatusUnavailable => "status.unavailable" {
            en: "Telemetry unavailable",
            zh_cn: "系统监控暂不可用",
        },
        CmdToggle => "cmd.toggle" {
            en: "Toggle System Telemetry Bar",
            zh_cn: "切换系统监控栏",
        },
        CmdToggleDesc => "cmd.toggle_desc" {
            en: "Show or hide the real-time system telemetry bar",
            zh_cn: "显示或隐藏实时系统监控栏",
        },
        CmdCycleStyle => "cmd.cycle_style" {
            en: "Cycle Telemetry Style",
            zh_cn: "切换系统监控样式",
        },
        CmdCycleStyleDesc => "cmd.cycle_style_desc" {
            en: "Switch between Compact, Bars, Detailed, and Minimal styles",
            zh_cn: "在紧凑、进度条、详细与极简样式间循环切换",
        },
        CmdCyclePosition => "cmd.cycle_position" {
            en: "Cycle Telemetry Position",
            zh_cn: "切换系统监控位置",
        },
        CmdCyclePositionDesc => "cmd.cycle_position_desc" {
            en: "Move telemetry between Top Bar, Bottom Bar, and Status Bar",
            zh_cn: "在顶部栏、底部栏与状态栏之间移动系统监控",
        },
        CmdOpenSettings => "cmd.open_settings" {
            en: "Configure System Telemetry",
            zh_cn: "配置系统监控",
        },
        CmdOpenSettingsDesc => "cmd.open_settings_desc" {
            en: "Open Preferences to the System Telemetry settings tab",
            zh_cn: "打开偏好设置的系统监控选项卡",
        },
    }
}

pawsh_core::define_catalog! {
    pub catalog TelemetryCmdKey (namespace = "cmd") {
        ToggleTitle => "telemetry.toggle.title" {
            en: "Toggle System Telemetry Bar",
            zh_cn: "切换系统监控栏",
        },
        ToggleDesc => "telemetry.toggle.desc" {
            en: "Show or hide the real-time system telemetry bar",
            zh_cn: "显示或隐藏实时系统监控栏",
        },
        CycleStyleTitle => "telemetry.cycle_style.title" {
            en: "Cycle Telemetry Style",
            zh_cn: "切换系统监控样式",
        },
        CycleStyleDesc => "telemetry.cycle_style.desc" {
            en: "Switch between Compact, Bars, Detailed, and Minimal styles",
            zh_cn: "在紧凑、进度条、详细与极简样式间循环切换",
        },
        CyclePositionTitle => "telemetry.cycle_position.title" {
            en: "Cycle Telemetry Position",
            zh_cn: "切换系统监控位置",
        },
        CyclePositionDesc => "telemetry.cycle_position.desc" {
            en: "Move telemetry between Top Bar, Bottom Bar, and Status Bar",
            zh_cn: "在顶部栏、底部栏与状态栏之间移动系统监控",
        },
        OpenSettingsTitle => "telemetry.open_settings.title" {
            en: "Configure System Telemetry",
            zh_cn: "配置系统监控",
        },
        OpenSettingsDesc => "telemetry.open_settings.desc" {
            en: "Open Preferences to the System Telemetry settings tab",
            zh_cn: "打开偏好设置的系统监控选项卡",
        },
    }
}

pub const TELEMETRY_BUNDLE_EN: TranslationBundle = TelemetryKey::BUNDLE_EN;
pub const TELEMETRY_BUNDLE_ZH_CN: TranslationBundle = TelemetryKey::BUNDLE_ZH_CN;
pub const TELEMETRY_CMD_BUNDLE_EN: TranslationBundle = TelemetryCmdKey::BUNDLE_EN;
pub const TELEMETRY_CMD_BUNDLE_ZH_CN: TranslationBundle = TelemetryCmdKey::BUNDLE_ZH_CN;

pub const TELEMETRY_BUNDLES: &[TranslationBundle] = &[
    TELEMETRY_BUNDLE_EN,
    TELEMETRY_BUNDLE_ZH_CN,
    TELEMETRY_CMD_BUNDLE_EN,
    TELEMETRY_CMD_BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale};

    #[test]
    fn telemetry_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(TelemetryKey);
        pawsh_core::assert_catalog_valid!(TelemetryCmdKey);
    }

    #[test]
    fn metric_cores_formats_in_both_locales() {
        let reg = I18nRegistry::new();
        reg.register_bundles(
            &pawsh_core::PluginId::from(crate::PLUGIN_ID),
            TELEMETRY_BUNDLES,
        );
        assert_eq!(
            reg.snapshot().fmt(TelemetryKey::metric_cores(16usize)),
            "16C"
        );
        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.snapshot().fmt(TelemetryKey::metric_cores(16usize)),
            "16核"
        );
    }
}
