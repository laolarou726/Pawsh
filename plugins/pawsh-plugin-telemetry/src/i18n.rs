//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.telemetry`.

use pawsh_core::{Locale, TranslationBundle};

pub const TELEMETRY_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "telemetry",
    Locale::En,
    &[
        ("tab.title", "Telemetry"),
        ("header.title", "System Telemetry"),
        (
            "header.subtitle",
            "Live CPU, memory, network & host metrics for local and SSH sessions",
        ),
        ("section.display", "Display & Layout"),
        ("section.metrics", "Visible Metrics"),
        ("section.sampling", "Refresh & Transport"),
        ("section.live", "Active Probe Snapshot"),
        ("toggle.enabled.title", "Show Telemetry Bar"),
        (
            "toggle.enabled.desc",
            "Display real-time CPU, memory, and network stats",
        ),
        ("toggle.cpu.title", "CPU Usage"),
        (
            "toggle.cpu.desc",
            "Show aggregate CPU utilization percentage",
        ),
        ("toggle.mem.title", "Memory Usage"),
        ("toggle.mem.desc", "Show used and total RAM capacity"),
        ("toggle.net.title", "Network RX / TX"),
        (
            "toggle.net.desc",
            "Show live download and upload throughput",
        ),
        ("toggle.cpu_model.title", "CPU Model & Cores"),
        (
            "toggle.cpu_model.desc",
            "Show processor brand name and logical core count",
        ),
        ("toggle.load_uptime.title", "Load & Uptime"),
        (
            "toggle.load_uptime.desc",
            "Show 1m/5m/15m load average and host uptime",
        ),
        ("toggle.remote.title", "SSH Remote Telemetry"),
        (
            "toggle.remote.desc",
            "Probe connected SSH hosts via independent non-PTY exec channel",
        ),
        ("field.position", "Bar Position"),
        ("field.style", "Display Style"),
        ("field.interval", "Refresh Interval"),
        ("position.top_bar", "Top Bar"),
        ("position.bottom_bar", "Bottom Bar"),
        ("position.status_bar", "Status Bar"),
        ("style.compact", "Compact"),
        ("style.bars", "Bars"),
        ("style.detailed", "Detailed"),
        ("style.minimal", "Minimal"),
        ("badge.local", "LOCAL"),
        ("badge.ssh", "SSH"),
        ("metric.cpu", "CPU"),
        ("metric.mem", "MEM"),
        ("metric.load", "LOAD"),
        ("metric.up", "UP"),
        ("metric.cores", "{count}C"),
        ("status.collecting", "Collecting telemetry…"),
        ("status.unsupported", "Telemetry unsupported on remote host"),
        ("status.unavailable", "Telemetry unavailable"),
        ("cmd.toggle", "Toggle System Telemetry Bar"),
        (
            "cmd.toggle_desc",
            "Show or hide the real-time system telemetry bar",
        ),
        ("cmd.cycle_style", "Cycle Telemetry Style"),
        (
            "cmd.cycle_style_desc",
            "Switch between Compact, Bars, Detailed, and Minimal styles",
        ),
        ("cmd.cycle_position", "Cycle Telemetry Position"),
        (
            "cmd.cycle_position_desc",
            "Move telemetry between Top Bar, Bottom Bar, and Status Bar",
        ),
        ("cmd.open_settings", "Configure System Telemetry"),
        (
            "cmd.open_settings_desc",
            "Open Preferences to the System Telemetry settings tab",
        ),
    ],
);

pub const TELEMETRY_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "telemetry",
    Locale::ZhCn,
    &[
        ("tab.title", "系统监控"),
        ("header.title", "系统信息监控"),
        (
            "header.subtitle",
            "支持本地终端与 SSH 远程主机的实时 CPU、内存与网络状态",
        ),
        ("section.display", "显示与布局"),
        ("section.metrics", "显示指标"),
        ("section.sampling", "刷新与传输"),
        ("section.live", "当前采集状态"),
        ("toggle.enabled.title", "显示系统监控栏"),
        ("toggle.enabled.desc", "实时展示 CPU、内存与网络收发速率"),
        ("toggle.cpu.title", "CPU 使用率"),
        ("toggle.cpu.desc", "显示处理器总体占用百分比"),
        ("toggle.mem.title", "内存占用"),
        ("toggle.mem.desc", "显示已用与总内存容量"),
        ("toggle.net.title", "网络收发速率"),
        ("toggle.net.desc", "显示实时下行与上行带宽"),
        ("toggle.cpu_model.title", "CPU 型号与核心数"),
        ("toggle.cpu_model.desc", "显示处理器型号及逻辑核心数量"),
        ("toggle.load_uptime.title", "负载与运行时间"),
        (
            "toggle.load_uptime.desc",
            "显示 1/5/15 分钟系统负载及主机运行时长",
        ),
        ("toggle.remote.title", "SSH 远程主机监控"),
        (
            "toggle.remote.desc",
            "通过独立非交互 exec 通道采集已连接 SSH 主机状态",
        ),
        ("field.position", "停靠位置"),
        ("field.style", "视觉样式"),
        ("field.interval", "刷新频率"),
        ("position.top_bar", "顶部栏"),
        ("position.bottom_bar", "底部栏"),
        ("position.status_bar", "状态栏"),
        ("style.compact", "紧凑"),
        ("style.bars", "进度条"),
        ("style.detailed", "详细"),
        ("style.minimal", "极简"),
        ("badge.local", "本地"),
        ("badge.ssh", "SSH"),
        ("metric.cpu", "CPU"),
        ("metric.mem", "内存"),
        ("metric.load", "负载"),
        ("metric.up", "运行"),
        ("metric.cores", "{count}核"),
        ("status.collecting", "正在采集系统信息…"),
        ("status.unsupported", "远程主机不支持系统监控"),
        ("status.unavailable", "系统监控暂不可用"),
        ("cmd.toggle", "切换系统监控栏"),
        ("cmd.toggle_desc", "显示或隐藏实时系统监控栏"),
        ("cmd.cycle_style", "切换系统监控样式"),
        (
            "cmd.cycle_style_desc",
            "在紧凑、进度条、详细与极简样式间循环切换",
        ),
        ("cmd.cycle_position", "切换系统监控位置"),
        (
            "cmd.cycle_position_desc",
            "在顶部栏、底部栏与状态栏之间移动系统监控",
        ),
        ("cmd.open_settings", "配置系统监控"),
        ("cmd.open_settings_desc", "打开偏好设置的系统监控选项卡"),
    ],
);

pub const TELEMETRY_CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("telemetry.toggle.title", "Toggle System Telemetry Bar"),
        (
            "telemetry.toggle.desc",
            "Show or hide the real-time system telemetry bar",
        ),
        ("telemetry.cycle_style.title", "Cycle Telemetry Style"),
        (
            "telemetry.cycle_style.desc",
            "Switch between Compact, Bars, Detailed, and Minimal styles",
        ),
        ("telemetry.cycle_position.title", "Cycle Telemetry Position"),
        (
            "telemetry.cycle_position.desc",
            "Move telemetry between Top Bar, Bottom Bar, and Status Bar",
        ),
        (
            "telemetry.open_settings.title",
            "Configure System Telemetry",
        ),
        (
            "telemetry.open_settings.desc",
            "Open Preferences to the System Telemetry settings tab",
        ),
    ],
);

pub const TELEMETRY_CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("telemetry.toggle.title", "切换系统监控栏"),
        ("telemetry.toggle.desc", "显示或隐藏实时系统监控栏"),
        ("telemetry.cycle_style.title", "切换系统监控样式"),
        (
            "telemetry.cycle_style.desc",
            "在紧凑、进度条、详细与极简样式间循环切换",
        ),
        ("telemetry.cycle_position.title", "切换系统监控位置"),
        (
            "telemetry.cycle_position.desc",
            "在顶部栏、底部栏与状态栏之间移动系统监控",
        ),
        ("telemetry.open_settings.title", "配置系统监控"),
        (
            "telemetry.open_settings.desc",
            "打开偏好设置的系统监控选项卡",
        ),
    ],
);

pub const TELEMETRY_BUNDLES: &[TranslationBundle] = &[
    TELEMETRY_BUNDLE_EN,
    TELEMETRY_BUNDLE_ZH_CN,
    TELEMETRY_CMD_BUNDLE_EN,
    TELEMETRY_CMD_BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn assert_bundle_pair_parity(en: &TranslationBundle, zh: &TranslationBundle) {
        assert_eq!(en.namespace, zh.namespace);
        let en_keys: HashSet<&str> = en
            .entries
            .iter()
            .map(|(k, v)| {
                assert_ne!(*k, "");
                assert_ne!(*v, "", "empty EN value for key {k}");
                *k
            })
            .collect();
        let zh_keys: HashSet<&str> = zh
            .entries
            .iter()
            .map(|(k, v)| {
                assert_ne!(*k, "");
                assert_ne!(*v, "", "empty ZH value for key {k}");
                *k
            })
            .collect();

        assert_eq!(en_keys.len(), en.entries.len());
        assert_eq!(zh_keys.len(), zh.entries.len());
        assert_eq!(en_keys, zh_keys);
    }

    #[test]
    fn en_and_zh_cn_bundles_have_exact_key_parity_and_non_empty_values() {
        assert_bundle_pair_parity(&TELEMETRY_BUNDLE_EN, &TELEMETRY_BUNDLE_ZH_CN);
        assert_bundle_pair_parity(&TELEMETRY_CMD_BUNDLE_EN, &TELEMETRY_CMD_BUNDLE_ZH_CN);
    }
}
