//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.motion`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "motion",
    Locale::En,
    &[
        ("plugin.name", "Smooth Motion"),
        (
            "plugin.desc",
            "GPU-frame-paced animations, spring physics, and low-end PC performance presets.",
        ),
        ("tab.title", "Motion"),
        ("section.presets", "Performance Preset"),
        ("section.sandbox", "Live Preview Sandbox"),
        ("section.system", "System & Frame Pacing"),
        ("section.effects", "Animation Effects"),
        ("badge.custom", "Custom"),
        ("badge.default", "Default"),
        ("badge.os_reduced", "OS: Reduced"),
        ("badge.os_normal", "OS: Normal"),
        ("badge.native_hz", "Native Hz"),
        ("badge.fps_cap", "{fps} FPS"),
        ("badge.springs", "Springs"),
        ("badge.eased", "Ease-Out"),
        ("badge.instant", "Instant"),
        ("badge.slide", "Slide"),
        ("badge.fade_only", "Fade-Only"),
        ("action.reset", "Reset Defaults"),
        ("action.replay", "Replay"),
        ("action.ignore_os", "Ignore OS Setting"),
        ("action.open_acrylic", "Acrylic Settings →"),
        ("preset.ultra.name", "Ultra"),
        ("preset.ultra.tag", "Native Hz"),
        (
            "preset.ultra.desc",
            "Full springs, slides, stagger & shadows",
        ),
        ("preset.balanced.name", "Balanced"),
        ("preset.balanced.tag", "Recommended"),
        (
            "preset.balanced.desc",
            "Crisp 0.9× timing with fluid springs",
        ),
        ("preset.low_end.name", "Low-End PC"),
        ("preset.low_end.tag", "30 FPS"),
        (
            "preset.low_end.desc",
            "Fade-only, no springs, stagger or shadows",
        ),
        ("preset.minimal.name", "Minimal"),
        ("preset.minimal.tag", "Fast Fade"),
        ("preset.minimal.desc", "Ultra-brief opacity fades at 30 FPS"),
        ("preset.off.name", "Off"),
        ("preset.off.tag", "0 ms"),
        (
            "preset.off.desc",
            "Zero animations & zero extra GPU redraws",
        ),
        ("sandbox.switch_label", "Control Spring"),
        ("sandbox.seg_a", "Overview"),
        ("sandbox.seg_b", "Terminal"),
        ("sandbox.seg_c", "Remote"),
        ("sandbox.card_title", "Page & Stagger Transition"),
        (
            "sandbox.card_desc",
            "Adjust presets or toggles below and click Replay to feel the exact timing.",
        ),
        ("sandbox.chip_1", "Header"),
        ("sandbox.chip_2", "Content"),
        ("sandbox.chip_3", "Actions"),
        ("reduced.label", "Reduced Motion"),
        ("reduced.follow_system", "Follow OS"),
        ("reduced.always_reduce", "Always Reduce"),
        ("reduced.ignore_system", "Ignore OS"),
        ("reduced.override_title", "Reduced Motion Active"),
        (
            "reduced.override_desc",
            "Animations are currently paused because reduced motion is active. Choose Ignore OS to override.",
        ),
        ("speed.label", "Animation Speed"),
        (
            "speed.hint",
            "Scales transition durations from fast (0.25×) to relaxed (2.0×).",
        ),
        ("fps.label", "Frame Rate Cap"),
        ("fps.native", "Native"),
        ("fps.60", "60 FPS"),
        ("fps.30", "30 FPS"),
        ("fps.20", "20 FPS"),
        (
            "fps.hint",
            "Capping animation redraws saves CPU/GPU power on integrated graphics, VMs, and battery.",
        ),
        ("toggle.springs.title", "Spring Physics"),
        (
            "toggle.springs.desc",
            "Velocity-preserving damped springs instead of simple ease-out curves",
        ),
        ("toggle.smooth_scroll.title", "Smooth Scrolling"),
        (
            "toggle.smooth_scroll.desc",
            "Smoothly glide mouse-wheel scrolling across UI lists and terminal scrollback",
        ),
        ("toggle.controls.title", "Control Micro-Animations"),
        (
            "toggle.controls.desc",
            "Animate switches, segmented pills, tabs, and selection transitions",
        ),
        ("toggle.pages.title", "Page & Tab Transitions"),
        (
            "toggle.pages.desc",
            "Smoothly transition between OOBE steps, Settings tabs, and plugin views",
        ),
        ("toggle.slides.title", "Directional Slide Motion"),
        (
            "toggle.slides.desc",
            "Use directional slide + fade; turn off for lightweight opacity crossfades",
        ),
        ("toggle.stagger.title", "Staggered Entrance Choreography"),
        (
            "toggle.stagger.desc",
            "Cascade cards and sections sequentially in OOBE and overview grids",
        ),
        ("toggle.panels.title", "Sidebar & Drawer Glide"),
        (
            "toggle.panels.desc",
            "Animate SSH sidebar and SFTP drawer width smoothly on open and close",
        ),
        (
            "toggle.overlays.title",
            "Modal, Popover & Toast Transitions",
        ),
        (
            "toggle.overlays.desc",
            "Smooth enter and exit choreography for floating dialogs and popovers",
        ),
        ("toggle.oobe.title", "Simplified OOBE Animations"),
        (
            "toggle.oobe.desc",
            "Keep the first-run setup wizard fade-only with zero stagger overhead",
        ),
        ("toggle.shadows.title", "Animated Elevation Shadows"),
        (
            "toggle.shadows.desc",
            "Render multi-pass blurred elevation shadows during focus and hover states",
        ),
        ("toggle.cursor.title", "Smooth Breathing Terminal Cursor"),
        (
            "toggle.cursor.desc",
            "30 FPS smooth cursor fade/pulse instead of low-power 530ms binary blink",
        ),
        ("tip.acrylic.title", "Running on Integrated GPU or RDP?"),
        (
            "tip.acrylic.desc",
            "Switching window backdrop to Opaque further lowers compositor overhead alongside Low-End PC motion.",
        ),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "motion",
    Locale::ZhCn,
    &[
        ("plugin.name", "平滑动效"),
        (
            "plugin.desc",
            "GPU 帧率同步动画、物理弹簧与低配电脑性能预设。",
        ),
        ("tab.title", "动效"),
        ("section.presets", "性能预设"),
        ("section.sandbox", "实时交互预览"),
        ("section.system", "系统与帧率控制"),
        ("section.effects", "动效细分开关"),
        ("badge.custom", "自定义"),
        ("badge.default", "默认"),
        ("badge.os_reduced", "系统：减弱动效"),
        ("badge.os_normal", "系统：正常"),
        ("badge.native_hz", "原生刷新率"),
        ("badge.fps_cap", "{fps} FPS"),
        ("badge.springs", "物理弹簧"),
        ("badge.eased", "轻缓动"),
        ("badge.instant", "零延迟"),
        ("badge.slide", "方向滑动"),
        ("badge.fade_only", "仅淡入淡出"),
        ("action.reset", "恢复默认"),
        ("action.replay", "重播预览"),
        ("action.ignore_os", "忽略系统设置"),
        ("action.open_acrylic", "前往毛玻璃设置 →"),
        ("preset.ultra.name", "极致"),
        ("preset.ultra.tag", "原生高刷"),
        ("preset.ultra.desc", "完整物理弹簧、滑动、交错入场与阴影"),
        ("preset.balanced.name", "均衡"),
        ("preset.balanced.tag", "推荐"),
        ("preset.balanced.desc", "0.9× 利落节奏与顺滑弹簧动效"),
        ("preset.low_end.name", "低配优化"),
        ("preset.low_end.tag", "30 FPS"),
        ("preset.low_end.desc", "仅淡入淡出，关闭弹簧、交错与重阴影"),
        ("preset.minimal.name", "极简"),
        ("preset.minimal.tag", "快速淡变"),
        ("preset.minimal.desc", "30 FPS 超短透明度过渡，极低占用"),
        ("preset.off.name", "关闭"),
        ("preset.off.tag", "0 ms"),
        ("preset.off.desc", "完全禁用动画，零额外 GPU 重绘"),
        ("sandbox.switch_label", "控件弹簧"),
        ("sandbox.seg_a", "概览"),
        ("sandbox.seg_b", "终端"),
        ("sandbox.seg_c", "远程"),
        ("sandbox.card_title", "页面与交错过渡预览"),
        (
            "sandbox.card_desc",
            "调整下方预设或开关后点击“重播预览”，立即体验实际动效节奏。",
        ),
        ("sandbox.chip_1", "标题"),
        ("sandbox.chip_2", "内容"),
        ("sandbox.chip_3", "操作"),
        ("reduced.label", "减弱动态效果"),
        ("reduced.follow_system", "跟随系统"),
        ("reduced.always_reduce", "始终减弱"),
        ("reduced.ignore_system", "忽略系统"),
        ("reduced.override_title", "已启用减弱动态效果"),
        (
            "reduced.override_desc",
            "当前动效因减弱动态效果而暂停。如需强制启用动画，请选择“忽略系统”。",
        ),
        ("speed.label", "动画速度倍率"),
        (
            "speed.hint",
            "缩放过渡时长，支持从极速 (0.25×) 到舒缓 (2.0×)。",
        ),
        ("fps.label", "动画帧率上限"),
        ("fps.native", "原生"),
        ("fps.60", "60 FPS"),
        ("fps.30", "30 FPS"),
        ("fps.20", "20 FPS"),
        (
            "fps.hint",
            "限制动画重绘帧率可在核显、虚拟机或电池模式下显著降低 CPU/GPU 占用。",
        ),
        ("toggle.springs.title", "物理弹簧曲线"),
        (
            "toggle.springs.desc",
            "使用保留速度的阻尼弹簧，关闭后改用轻量缓动曲线",
        ),
        ("toggle.smooth_scroll.title", "平滑滚动"),
        (
            "toggle.smooth_scroll.desc",
            "为界面列表与终端回滚缓冲区启用顺滑的滚轮插值滚动",
        ),
        ("toggle.controls.title", "控件微动效"),
        (
            "toggle.controls.desc",
            "为开关、分段指示条、标签页与选中卡片启用平滑过渡",
        ),
        ("toggle.pages.title", "页面与标签切换过渡"),
        (
            "toggle.pages.desc",
            "在引导向导 (OOBE)、设置分类与插件视图切换时启用过渡动画",
        ),
        ("toggle.slides.title", "方向滑动位移"),
        (
            "toggle.slides.desc",
            "页面切换叠加方向滑动；关闭后仅使用更轻量的透明度淡变",
        ),
        ("toggle.stagger.title", "交错入场编排"),
        (
            "toggle.stagger.desc",
            "在引导页和网格卡片中按序错落显示子元素",
        ),
        ("toggle.panels.title", "侧边栏与抽屉平滑展开"),
        (
            "toggle.panels.desc",
            "平滑动画展开或收起 SSH 侧边栏与 SFTP 抽屉",
        ),
        ("toggle.overlays.title", "弹窗、浮层与提示动效"),
        (
            "toggle.overlays.desc",
            "为模态框、弹出菜单与通知条启用平滑进入和退出动画",
        ),
        ("toggle.oobe.title", "简化引导向导 (OOBE) 动效"),
        (
            "toggle.oobe.desc",
            "强制首次设置向导使用纯淡入淡出，禁用交错与位移",
        ),
        ("toggle.shadows.title", "动态层级阴影"),
        (
            "toggle.shadows.desc",
            "在悬停与焦点切换时渲染多层模糊阴影（核显建议关闭）",
        ),
        ("toggle.cursor.title", "终端平滑呼吸光标"),
        (
            "toggle.cursor.desc",
            "使用 30 FPS 平滑渐变光标，关闭后回落为低功耗 530ms 闪烁",
        ),
        ("tip.acrylic.title", "在核显、老旧设备或远程桌面中使用？"),
        (
            "tip.acrylic.desc",
            "配合低配优化预设，将窗口背景切换为“不透明”可进一步减少合成器开销。",
        ),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("pawsh.motion.cycle_preset.title", "Cycle Motion Preset"),
        (
            "pawsh.motion.cycle_preset.desc",
            "Cycle animation performance preset (Ultra → Balanced → Low-End → Minimal → Off)",
        ),
        (
            "pawsh.motion.toggle_low_end.title",
            "Toggle Low-End PC Motion Mode",
        ),
        (
            "pawsh.motion.toggle_low_end.desc",
            "Quickly switch between Low-End PC (30 FPS fade-only) and your previous preset",
        ),
        (
            "pawsh.motion.toggle_smooth_scrolling.title",
            "Toggle Smooth Scrolling",
        ),
        (
            "pawsh.motion.toggle_smooth_scrolling.desc",
            "Switch between smooth spring scrolling and instant step scrolling across the app",
        ),
        (
            "pawsh.motion.toggle_reduce_motion.title",
            "Toggle Reduce Motion",
        ),
        (
            "pawsh.motion.toggle_reduce_motion.desc",
            "Switch between smooth animations and instant 0ms transitions",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.title",
            "Toggle Breathing Cursor",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.desc",
            "Switch between smooth sine-breathing cursor and binary blink",
        ),
        ("pawsh.motion.open_settings.title", "Open Motion Settings"),
        (
            "pawsh.motion.open_settings.desc",
            "Open Preferences directly to the Motion & Low-End PC Performance tab",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("pawsh.motion.cycle_preset.title", "切换动效性能预设"),
        (
            "pawsh.motion.cycle_preset.desc",
            "循环切换动效预设（极致 → 均衡 → 低配优化 → 极简 → 关闭）",
        ),
        ("pawsh.motion.toggle_low_end.title", "切换低配电脑动效模式"),
        (
            "pawsh.motion.toggle_low_end.desc",
            "在低配优化模式（30 FPS 纯淡变）与先前预设之间快速切换",
        ),
        ("pawsh.motion.toggle_smooth_scrolling.title", "切换平滑滚动"),
        (
            "pawsh.motion.toggle_smooth_scrolling.desc",
            "在平滑插值滚动与即时步进滚动之间切换",
        ),
        (
            "pawsh.motion.toggle_reduce_motion.title",
            "切换减弱动态效果",
        ),
        (
            "pawsh.motion.toggle_reduce_motion.desc",
            "在平滑动画与零延迟即时切换之间切换",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.title",
            "切换光标呼吸动效",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.desc",
            "在平滑呼吸渐变光标与普通闪烁光标之间切换",
        ),
        ("pawsh.motion.open_settings.title", "打开动效设置"),
        (
            "pawsh.motion.open_settings.desc",
            "打开偏好设置并直接跳转到动效与低配优化标签页",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
