//! Accessibility metadata, keyboard activation/roving navigation helpers, and
//! WCAG 2.1 SC 1.4.11 high-contrast keyboard focus ring styling for [`crate`] components.
//!
//! Zero application or domain coupling — depends strictly on `gpui` and [`ComponentTheme`].
//! Higher layers (`pawsh-ui::a11y`) map [`ComponentA11yRole`] and [`A11yProps`] directly
//! into the platform accessibility tree (`A11yTree`).

use crate::scale::ui_rem;
use crate::tokens::{
    ComponentTheme, composite_hsla_over, contrast_fg_for, hsla_relative_luminance,
};
use gpui_kit::{
    App, BoxShadow, Div, Hsla, Keystroke, ParentElement, Styled, Window, div, point, px,
};
use std::rc::Rc;

/// Minimum WCAG 2.1 SC 1.4.11 non-text contrast ratio for keyboard focus indicators (`3.0:1`).
pub const MIN_FOCUS_RING_CONTRAST: f32 = 3.0;

/// Minimum WCAG contrast ratio enforced for keyboard focus rings in High-Contrast themes (`4.5:1`).
pub const MIN_HC_FOCUS_RING_CONTRAST: f32 = 4.5;

/// Semantic accessibility role exposed by standalone [`crate`] UI controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ComponentA11yRole {
    /// Interactive push button (`Button`, `SplitButton`, `Chip`).
    #[default]
    Button,
    /// Icon-only button requiring an explicit accessible label (`IconButton`).
    IconButton,
    /// Modal or non-modal dialog container (`Modal`).
    Dialog,
    /// Single-line text entry (`TextInput`).
    TextField,
    /// Search text entry (`SearchInput`).
    SearchField,
    /// Masked password / secret entry (`SecretInput`).
    PasswordField,
    /// Container for tabs or segmented options (`SegmentedControl`).
    TabList,
    /// Selectable tab inside a tab list (`TabPill`, `SegmentedOption`).
    Tab,
    /// Toolbar container grouping interactive controls.
    Toolbar,
    /// Navigation landmark container.
    Navigation,
    /// List / menu container.
    List,
    /// Interactive item inside a list or navigation rail (`ListRow`, `NavRailItem`).
    ListItem,
    /// Tri-state or boolean checkbox (`Checkbox`).
    Checkbox,
    /// Boolean on/off switch (`Switch`, `ToggleRow`).
    Switch,
    /// Expandable disclosure trigger (`CollapsibleSection`).
    Disclosure,
    /// Generic labeled UI landmark region (`DrawerContainer`, `Card`).
    Region,
    /// Urgent notification / alert (`Toast`, `Banner`).
    Alert,
    /// Non-urgent status indicator.
    Status,
}

impl ComponentA11yRole {
    /// Canonical WAI-ARIA role string for diagnostics and cross-layer mapping.
    #[inline]
    #[must_use]
    pub const fn as_aria_str(self) -> &'static str {
        match self {
            Self::Button | Self::IconButton | Self::Disclosure => "button",
            Self::Dialog => "dialog",
            Self::TextField | Self::PasswordField => "textbox",
            Self::SearchField => "searchbox",
            Self::TabList => "tablist",
            Self::Tab => "tab",
            Self::Toolbar => "toolbar",
            Self::Navigation => "navigation",
            Self::List => "list",
            Self::ListItem => "listitem",
            Self::Checkbox => "checkbox",
            Self::Switch => "switch",
            Self::Region => "region",
            Self::Alert => "alert",
            Self::Status => "status",
        }
    }

    /// Returns `true` when this role participates in roving arrow-key navigation.
    #[inline]
    #[must_use]
    pub const fn supports_roving_arrows(self) -> bool {
        matches!(
            self,
            Self::TabList | Self::Tab | Self::Toolbar | Self::List | Self::ListItem
        )
    }
}

/// Pure-data accessibility attributes attached to interactive [`crate`] controls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct A11yProps {
    /// Primary accessible name announced by screen readers.
    pub label: Option<gpui_kit::SharedString>,
    /// Secondary descriptive hint (e.g. subtitle, tooltip, or validation text).
    pub description: Option<gpui_kit::SharedString>,
    /// Semantic UI role.
    pub role: Option<ComponentA11yRole>,
    /// Whether the control is currently selected (tabs, list items, segmented options).
    pub selected: Option<bool>,
    /// Whether an expandable container/menu is currently open.
    pub expanded: Option<bool>,
    /// Checked/toggled state for checkboxes and switches.
    pub checked: Option<bool>,
    /// Whether the control is disabled and skipped during keyboard traversal.
    pub disabled: bool,
    /// Whether this control acts as a blocking modal focus-trap container.
    pub modal: bool,
    /// Whether the high-contrast keyboard focus ring should be rendered.
    pub focus_ring: bool,
    /// Optional explicit roving tab index (`0` = reachable via Tab, `-1` = programmatic/arrow only).
    pub tab_index: Option<i32>,
    /// Optional keyboard shortcut hint (e.g. `"Ctrl+S"`).
    pub shortcut: Option<gpui_kit::SharedString>,
}

impl A11yProps {
    /// Creates an empty default [`A11yProps`] bag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn label(mut self, label: impl Into<gpui_kit::SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn description(mut self, description: impl Into<gpui_kit::SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn role(mut self, role: ComponentA11yRole) -> Self {
        self.role = Some(role);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    pub fn focus_ring(mut self, focus_ring: bool) -> Self {
        self.focus_ring = focus_ring;
        self
    }

    pub fn tab_index(mut self, tab_index: i32) -> Self {
        self.tab_index = Some(tab_index);
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<gpui_kit::SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Returns the explicit accessible label if non-empty, otherwise `fallback`.
    #[must_use]
    pub fn effective_label<'a>(&'a self, fallback: &'a str) -> &'a str {
        match self.label.as_deref() {
            Some(label) if !label.trim().is_empty() => label,
            _ => fallback,
        }
    }
}

/// Trait implemented by interactive [`crate`] controls exposing structured accessibility
/// metadata and focusability invariants.
pub trait FocusableControl {
    /// Returns the resolved [`A11yProps`] describing this control's semantic role, label, and state.
    fn a11y_props(&self) -> A11yProps;

    /// Returns `true` when this control can receive keyboard focus.
    #[inline]
    fn is_focusable(&self) -> bool {
        !self.a11y_props().disabled
    }

    /// Effective tab stop index (`0` for focusable controls unless overridden, `-1` when disabled).
    #[inline]
    fn tab_index(&self) -> i32 {
        let props = self.a11y_props();
        if props.disabled {
            -1
        } else {
            props.tab_index.unwrap_or(0)
        }
    }
}

/// Direction of roving keyboard navigation inside a `TabList`, `Toolbar`, or `List`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RovingDirection {
    /// Move to previous enabled item (`Left` or `Up`).
    Prev,
    /// Move to next enabled item (`Right` or `Down`).
    Next,
    /// Jump to first enabled item (`Home`).
    First,
    /// Jump to last enabled item (`End`).
    Last,
}

/// Axis along which arrow keys move focus in a roving control group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RovingOrientation {
    /// Horizontal controls (`Left`/`Right`/`Home`/`End`) — e.g. `TabList`, `Toolbar`, `SegmentedControl`.
    Horizontal,
    /// Vertical controls (`Up`/`Down`/`Home`/`End`) — e.g. `List`, `NavRailItem`.
    Vertical,
    /// Accepts both horizontal and vertical arrows (`Left`/`Right`/`Up`/`Down`/`Home`/`End`).
    Both,
}

/// Callback invoked when a roving arrow/`Home`/`End` key is pressed on a focused control.
pub type RovingKeyHandler = Rc<dyn Fn(RovingDirection, &mut Window, &mut App)>;

/// Returns `true` when `keystroke` is an unmodified `Enter` or `Space` keyboard activation key.
#[inline]
#[must_use]
pub fn is_activation_key(keystroke: &Keystroke) -> bool {
    let m = &keystroke.modifiers;
    if m.control || m.alt || m.platform || m.function {
        return false;
    }
    matches!(keystroke.key.as_str(), "enter" | "space")
}

/// Returns `true` when `keystroke` is an unmodified `Escape` dismissal key.
#[inline]
#[must_use]
pub fn is_escape_key(keystroke: &Keystroke) -> bool {
    let m = &keystroke.modifiers;
    !m.control && !m.alt && !m.platform && !m.shift && !m.function && keystroke.key == "escape"
}

/// Translates an unmodified arrow/`Home`/`End` keystroke into a [`RovingDirection`] for `orientation`.
#[inline]
#[must_use]
pub fn roving_direction_for_key(
    keystroke: &Keystroke,
    orientation: RovingOrientation,
) -> Option<RovingDirection> {
    let m = &keystroke.modifiers;
    if m.control || m.alt || m.platform || m.function {
        return None;
    }
    match (orientation, keystroke.key.as_str()) {
        (RovingOrientation::Horizontal | RovingOrientation::Both, "left")
        | (RovingOrientation::Vertical | RovingOrientation::Both, "up") => {
            Some(RovingDirection::Prev)
        }
        (RovingOrientation::Horizontal | RovingOrientation::Both, "right")
        | (RovingOrientation::Vertical | RovingOrientation::Both, "down") => {
            Some(RovingDirection::Next)
        }
        (_, "home") => Some(RovingDirection::First),
        (_, "end") => Some(RovingDirection::Last),
        _ => None,
    }
}

/// Computes the next enabled item index in `0..len` for a roving [`RovingDirection`] with
/// deterministic wrap-around while skipping disabled items.
#[must_use]
pub fn step_roving_index(
    current: usize,
    len: usize,
    direction: RovingDirection,
    is_enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match direction {
        RovingDirection::First => (0..len).find(|&i| is_enabled(i)),
        RovingDirection::Last => (0..len).rev().find(|&i| is_enabled(i)),
        RovingDirection::Next => {
            let start = current.min(len - 1);
            for offset in 1..=len {
                let idx = (start + offset) % len;
                if is_enabled(idx) {
                    return Some(idx);
                }
            }
            None
        }
        RovingDirection::Prev => {
            let start = current.min(len - 1);
            for offset in 1..=len {
                let idx = (start + len - offset) % len;
                if is_enabled(idx) {
                    return Some(idx);
                }
            }
            None
        }
    }
}

/// Computes WCAG 2.1 contrast ratio (`1.0..=21.0`) between two opaque [`Hsla`] colors.
#[inline]
#[must_use]
pub fn hsla_contrast_ratio(a: Hsla, b: Hsla) -> f32 {
    let la = hsla_relative_luminance(a);
    let lb = hsla_relative_luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// High-contrast keyboard focus ring styling parameters satisfying WCAG 2.1 SC 1.4.11 (`>= 3.0:1`).
#[derive(Clone, Debug, PartialEq)]
pub struct FocusRingStyle {
    /// Primary opaque focus outline color guaranteed `>= 3.0:1` against the target surface.
    pub ring_color: Hsla,
    /// Soft outer halo color paired with `ring_color`.
    pub outer_halo: Hsla,
    /// Focus ring stroke width in logical pixels.
    pub width_px: f32,
    /// Ready-to-apply GPUI box-shadow stack rendering a crisp two-tone non-clipped focus ring.
    pub shadows: Vec<BoxShadow>,
}

/// Resolves a focus ring color guaranteed to achieve at least [`MIN_FOCUS_RING_CONTRAST`] (`3.0:1`)
/// — or [`MIN_HC_FOCUS_RING_CONTRAST`] (`4.5:1`) when `theme.high_contrast` is enabled — against
/// `surface_bg`, honoring `theme.accent` whenever its contrast is sufficient.
#[must_use]
pub fn resolve_focus_ring_color(theme: &ComponentTheme, surface_bg: Hsla) -> Hsla {
    let min_ratio = if theme.high_contrast {
        MIN_HC_FOCUS_RING_CONTRAST
    } else {
        MIN_FOCUS_RING_CONTRAST
    };
    let opaque_surface = surface_bg.alpha(1.0);
    let opaque_accent = theme.accent.alpha(1.0);
    if hsla_contrast_ratio(opaque_accent, opaque_surface) >= min_ratio {
        return opaque_accent;
    }

    let opaque_focus = theme.focus_ring.alpha(1.0);
    if hsla_contrast_ratio(opaque_focus, opaque_surface) >= min_ratio {
        return opaque_focus;
    }

    let opaque_text = theme.text.alpha(1.0);
    if hsla_contrast_ratio(opaque_text, opaque_surface) >= min_ratio {
        return opaque_text;
    }

    contrast_fg_for(opaque_surface)
}

/// Builds a high-contrast keyboard [`FocusRingStyle`] calibrated for `surface_bg` and `theme`.
#[must_use]
pub fn focus_ring_style(theme: &ComponentTheme, surface_bg: Hsla) -> FocusRingStyle {
    let ring_color = resolve_focus_ring_color(theme, surface_bg);
    let separator_color = surface_bg.alpha(if theme.high_contrast { 1.0 } else { 0.95 });
    let outer_halo = ring_color.alpha(if theme.high_contrast {
        1.0
    } else if theme.is_light {
        0.24
    } else {
        0.30
    });
    let shadows = vec![
        // 1px contrast separator ensures the focus ring stands out even on solid-accent buttons.
        BoxShadow {
            color: separator_color,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: false,
        },
        // 2px crisp WCAG 1.4.11 high-contrast keyboard focus ring.
        BoxShadow {
            color: ring_color,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(3.0),
            inset: false,
        },
        // Subtle outer glow for peripheral scanability.
        BoxShadow {
            color: outer_halo,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(2.0),
            spread_radius: px(4.0),
            inset: false,
        },
    ];

    FocusRingStyle {
        ring_color,
        outer_halo,
        width_px: 2.0,
        shadows,
    }
}

/// Conditionally applies a WCAG 2.1 high-contrast keyboard focus ring over `theme.surface`.
#[inline]
pub fn apply_focus_ring<E: Styled>(el: E, focused: bool, theme: &ComponentTheme) -> E {
    apply_focus_ring_on_surface(el, focused, theme, theme.surface)
}

/// Conditionally applies a WCAG 2.1 high-contrast keyboard focus ring calibrated for `surface_bg`.
#[inline]
pub fn apply_focus_ring_on_surface<E: Styled>(
    el: E,
    focused: bool,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> E {
    if !focused {
        return el;
    }
    let style = focus_ring_style(theme, surface_bg);
    el.shadow(style.shadows)
}

/// Resolves the border stroke color used by [`focus_ring_overlay`], guaranteeing that the
/// alpha-composited outline over `surface_bg` still achieves `>= 3.0:1` (standard) or `>= 4.5:1`
/// (high-contrast).
#[must_use]
pub fn resolve_outline_focus_ring_color(theme: &ComponentTheme, surface_bg: Hsla) -> Hsla {
    let ring_color = resolve_focus_ring_color(theme, surface_bg);
    if theme.high_contrast {
        return ring_color.alpha(1.0);
    }
    let opaque_surface = surface_bg.alpha(1.0);
    for alpha in [0.85_f32, 0.92, 1.0] {
        let candidate = ring_color.alpha(alpha);
        let composited = composite_hsla_over(candidate, opaque_surface);
        if hsla_contrast_ratio(composited, opaque_surface) >= MIN_FOCUS_RING_CONTRAST {
            return candidate;
        }
    }
    ring_color.alpha(1.0)
}

/// Builds a sleek, border-only concentric WCAG 2.1 SC 1.4.11 (`>= 3.0:1`, `>= 4.5:1` in HC)
/// focus ring overlay for a `.relative()` control with `corner_radius_px`, `parent_border_px`,
/// and an optional transparent outer `gap_px` separating the ring from the control edge.
///
/// Unlike `BoxShadow`-based focus rings, this overlay leaves the interior completely transparent
/// so it never bleeds through translucent or acrylic control fills and never visually inflates
/// the control's solid body.
#[must_use]
pub fn focus_ring_overlay_with_gap(
    corner_radius_px: f32,
    parent_border_px: f32,
    gap_px: f32,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> Div {
    let halo_color = resolve_outline_focus_ring_color(theme, surface_bg);
    // Draw a tight 2px outer ring outside the parent's border edge (plus optional gap).
    // Because GPUI positions `.absolute()` children relative to the padding box, include
    // `parent_border_px` in the negative offset.
    let ring_stroke = 2.0_f32;
    let gap = gap_px.max(0.0);
    let offset = -(parent_border_px + ring_stroke + gap);
    let radius = (corner_radius_px + ring_stroke + gap).max(0.0);

    div()
        .absolute()
        .top(ui_rem(offset))
        .left(ui_rem(offset))
        .right(ui_rem(offset))
        .bottom(ui_rem(offset))
        .rounded(ui_rem(radius))
        .border_2()
        .border_color(halo_color)
}

/// Builds a sleek, border-only concentric WCAG 2.1 SC 1.4.11 (`>= 3.0:1`, `>= 4.5:1` in HC)
/// focus ring overlay for a `.relative()` control with `corner_radius_px` and `parent_border_px`.
///
/// Unlike `BoxShadow`-based focus rings, this overlay leaves the interior completely transparent
/// so it never bleeds through translucent or acrylic control fills.
#[must_use]
pub fn focus_ring_overlay(
    corner_radius_px: f32,
    parent_border_px: f32,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> Div {
    focus_ring_overlay_with_gap(corner_radius_px, parent_border_px, 0.0, theme, surface_bg)
}

/// Conditionally appends a border-only concentric WCAG 2.1 focus ring overlay with an outer
/// `gap_px` onto a `.relative()` element, avoiding `BoxShadow` interior bleed on
/// transparent/translucent controls.
#[inline]
pub fn apply_outline_focus_ring_with_gap<E: Styled + ParentElement>(
    el: E,
    focused: bool,
    corner_radius_px: f32,
    parent_border_px: f32,
    gap_px: f32,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> E {
    if !focused {
        return el;
    }
    el.child(focus_ring_overlay_with_gap(
        corner_radius_px,
        parent_border_px,
        gap_px,
        theme,
        surface_bg,
    ))
}

/// Conditionally appends a border-only concentric WCAG 2.1 focus ring overlay onto a `.relative()`
/// element, avoiding `BoxShadow` interior bleed on transparent/translucent controls.
#[inline]
pub fn apply_outline_focus_ring<E: Styled + ParentElement>(
    el: E,
    focused: bool,
    corner_radius_px: f32,
    parent_border_px: f32,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> E {
    apply_outline_focus_ring_with_gap(
        el,
        focused,
        corner_radius_px,
        parent_border_px,
        0.0,
        theme,
        surface_bg,
    )
}

/// Builds a border-only flush inset WCAG 2.1 SC 1.4.11 (`>= 3.0:1`, `>= 4.5:1` in HC) focus ring
/// overlay positioned inside a `.relative()` element so it is never clipped by `overflow_hidden()`
/// ancestors and never bleeds into the element's interior fill.
#[must_use]
pub fn focus_ring_inset_overlay(
    corner_radius_px: f32,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> Div {
    let halo_color = resolve_outline_focus_ring_color(theme, surface_bg);
    div()
        .absolute()
        .inset_0()
        .rounded(ui_rem(corner_radius_px.max(0.0)))
        .border_2()
        .border_color(halo_color)
}

/// Conditionally appends a border-only flush inset WCAG 2.1 focus ring overlay onto a
/// `.relative()` element.
#[inline]
pub fn apply_inset_focus_ring<E: Styled + ParentElement>(
    el: E,
    focused: bool,
    corner_radius_px: f32,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> E {
    if !focused {
        return el;
    }
    el.child(focus_ring_inset_overlay(
        corner_radius_px,
        theme,
        surface_bg,
    ))
}

/// Builds a border-only flush inset WCAG 2.1 SC 1.4.11 focus ring overlay whose corners match
/// `position` (`Only`/`First`/`Middle`/`Last`) and concentric `inner_r` inside a rounded bordered
/// container such as [`crate::SettingsGroup`].
#[must_use]
pub fn focus_ring_inset_overlay_for_group_row(
    position: crate::surface::GroupRowPosition,
    inner_r: gpui_kit::Pixels,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> Div {
    let halo_color = resolve_outline_focus_ring_color(theme, surface_bg);
    position.apply_corners(
        div()
            .absolute()
            .inset_0()
            .border_2()
            .border_color(halo_color),
        inner_r,
    )
}

/// Conditionally appends a group-position-aware border-only flush inset WCAG 2.1 focus ring
/// overlay onto a `.relative()` row element inside a [`crate::SettingsGroup`].
#[inline]
pub fn apply_group_row_inset_focus_ring<E: Styled + ParentElement>(
    el: E,
    focused: bool,
    position: crate::surface::GroupRowPosition,
    inner_r: gpui_kit::Pixels,
    theme: &ComponentTheme,
    surface_bg: Hsla,
) -> E {
    if !focused {
        return el;
    }
    el.child(focus_ring_inset_overlay_for_group_row(
        position, inner_r, theme, surface_bg,
    ))
}

/// Bilingual default accessible label for standard component affordances (`en` / `zh-CN`).
#[inline]
#[must_use]
pub const fn default_close_label(zh_cn: bool) -> &'static str {
    if zh_cn { "关闭" } else { "Close" }
}

/// Bilingual default accessible label for clearing an input field (`en` / `zh-CN`).
#[inline]
#[must_use]
pub const fn default_clear_label(zh_cn: bool) -> &'static str {
    if zh_cn { "清空输入" } else { "Clear input" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Modifiers, rgba};

    fn key(name: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: name.to_string(),
            key_char: None,
        }
    }

    #[test]
    fn focus_ring_meets_wcag_non_text_contrast_across_themes_and_extreme_accents() {
        let dark = ComponentTheme::dark_default();
        let light = ComponentTheme::light_default();

        for (name, theme, surface) in [
            ("dark-surface", dark, dark.surface),
            ("dark-bg", dark, dark.bg),
            ("light-surface", light, light.surface),
            ("light-bg", light, light.bg),
        ] {
            let style = focus_ring_style(&theme, surface);
            let ratio = hsla_contrast_ratio(style.ring_color, surface);
            assert!(
                ratio >= MIN_FOCUS_RING_CONTRAST,
                "{name} focus ring contrast {ratio:.2} < {MIN_FOCUS_RING_CONTRAST}"
            );
            assert_eq!(style.shadows.len(), 3);
        }

        // Low-contrast accent matching surface MUST automatically fall back to high-contrast ink.
        let mut low_contrast_dark = ComponentTheme::dark_default();
        low_contrast_dark.accent = low_contrast_dark.surface;
        low_contrast_dark.focus_ring = low_contrast_dark.surface;
        let fallback_dark = focus_ring_style(&low_contrast_dark, low_contrast_dark.surface);
        assert!(
            hsla_contrast_ratio(fallback_dark.ring_color, low_contrast_dark.surface)
                >= MIN_FOCUS_RING_CONTRAST
        );

        let mut low_contrast_light = ComponentTheme::light_default();
        low_contrast_light.accent = rgba(0xF8FAFCFF).into();
        low_contrast_light.focus_ring = rgba(0xF8FAFCFF).into();
        let fallback_light = focus_ring_style(&low_contrast_light, low_contrast_light.surface);
        assert!(
            hsla_contrast_ratio(fallback_light.ring_color, low_contrast_light.surface)
                >= MIN_FOCUS_RING_CONTRAST
        );
    }

    #[test]
    fn outline_focus_ring_overlay_leaves_interior_transparent_and_meets_wcag_across_themes() {
        for theme in [
            ComponentTheme::dark_default(),
            ComponentTheme::light_default(),
            ComponentTheme::high_contrast_dark_default(),
            ComponentTheme::high_contrast_light_default(),
        ] {
            let mut overlay = focus_ring_overlay(4.5, 0.0, &theme, theme.surface);
            assert!(
                overlay.style().background.is_none(),
                "border-only focus ring overlay must never paint a background fill"
            );
            assert!(overlay.style().border_color.is_some());

            let stroke = resolve_outline_focus_ring_color(&theme, theme.surface);
            let composited = composite_hsla_over(stroke, theme.surface.alpha(1.0));
            let ratio = hsla_contrast_ratio(composited, theme.surface.alpha(1.0));
            let min_expected = if theme.high_contrast {
                MIN_HC_FOCUS_RING_CONTRAST
            } else {
                MIN_FOCUS_RING_CONTRAST
            };
            assert!(
                ratio >= min_expected,
                "outline focus ring contrast {ratio:.2} < {min_expected} (hc={})",
                theme.high_contrast
            );

            let mut gap_overlay = focus_ring_overlay_with_gap(6.0, 0.0, 1.0, &theme, theme.surface);
            assert!(gap_overlay.style().background.is_none());
            assert!(gap_overlay.style().border_color.is_some());
            assert!(matches!(
                gap_overlay.style().inset.top,
                Some(gpui_kit::Length::Definite(
                    gpui_kit::DefiniteLength::Absolute(gpui_kit::AbsoluteLength::Rems(_))
                ))
            ));
            assert!(matches!(
                gap_overlay.style().corner_radii.top_left,
                Some(gpui_kit::AbsoluteLength::Rems(_))
            ));

            let mut inset_overlay = focus_ring_inset_overlay(6.0, &theme, theme.surface);
            assert!(inset_overlay.style().background.is_none());
            assert!(inset_overlay.style().border_color.is_some());
            assert!(matches!(
                inset_overlay.style().corner_radii.top_left,
                Some(gpui_kit::AbsoluteLength::Rems(_))
            ));
        }
    }

    #[test]
    fn keyboard_activation_escape_and_roving_helpers_handle_modifiers_and_wrapping() {
        assert!(is_activation_key(&key("enter")));
        assert!(is_activation_key(&key("space")));
        assert!(!is_activation_key(&key("escape")));
        assert!(is_escape_key(&key("escape")));

        let mut ctrl_enter = key("enter");
        ctrl_enter.modifiers.control = true;
        assert!(!is_activation_key(&ctrl_enter));

        assert_eq!(
            roving_direction_for_key(&key("right"), RovingOrientation::Horizontal),
            Some(RovingDirection::Next)
        );
        assert_eq!(
            roving_direction_for_key(&key("up"), RovingOrientation::Horizontal),
            None
        );
        assert_eq!(
            roving_direction_for_key(&key("down"), RovingOrientation::Vertical),
            Some(RovingDirection::Next)
        );
        assert_eq!(
            roving_direction_for_key(&key("home"), RovingOrientation::Vertical),
            Some(RovingDirection::First)
        );
        assert_eq!(
            roving_direction_for_key(&key("end"), RovingOrientation::Horizontal),
            Some(RovingDirection::Last)
        );

        // Skipping disabled index 1 and wrapping cleanly across 0..4
        let enabled = |idx: usize| idx != 1 && idx != 3;
        assert_eq!(
            step_roving_index(0, 4, RovingDirection::Next, enabled),
            Some(2)
        );
        assert_eq!(
            step_roving_index(2, 4, RovingDirection::Next, enabled),
            Some(0)
        );
        assert_eq!(
            step_roving_index(0, 4, RovingDirection::Prev, enabled),
            Some(2)
        );
        assert_eq!(
            step_roving_index(2, 4, RovingDirection::First, enabled),
            Some(0)
        );
        assert_eq!(
            step_roving_index(0, 4, RovingDirection::Last, enabled),
            Some(2)
        );
        assert_eq!(
            step_roving_index(0, 2, RovingDirection::Next, |_| false),
            None
        );
    }
}
