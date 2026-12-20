//! Layered keyboard and IME text input routing for `PawshWorkbench`:
//! 1. Core Settings custom font input (only while focused)
//! 2. Active UI plugins (`UiExtensionRegistry::handle_key_down` / `handle_text_input`, O(1) skipped when 0 plugins active)
//! 3. `Escape` dismissal of open popover / overlay / settings drawer
//! 4. Direct passthrough to the focused `Entity<TerminalPaneView>` (zero workbench re-render!)

use crate::core_settings::{CoreTerminalAction, TAB_TERMINAL};
use crate::terminal_pane::input::keystroke_to_terminal_input;
use crate::workbench::PawshWorkbench;
use gpui::{
    AnyElement, Bounds, Context, EntityInputHandler, IntoElement, KeyDownEvent, Keystroke,
    ParentElement, Pixels, Point, Size, Styled, UTF16Selection, Window, div, point, px, size,
};
use pawsh_core::TerminalInputEvent;
use pawsh_plugin_api::{HookFlags, HostEvent};
use pawsh_ui::ResolvedTheme;
use std::collections::VecDeque;
use std::ops::Range;

/// Returns `true` when `event` represents printable character input that should be delegated
/// to GPUI's platform layer and delivered exactly once to [`EntityInputHandler::replace_text_in_range`].
///
/// Non-printable keys (Enter, Backspace, Tab, Escape, Arrows, Function keys) and modified
/// shortcuts (`Ctrl+`, `Alt+`, `Cmd+`, `Fn+`) remain on the `on_key_down` path.
#[inline]
pub(crate) fn should_delegate_key_down_to_input_handler(event: &KeyDownEvent) -> bool {
    if event.prefer_character_input {
        return true;
    }
    let m = &event.keystroke.modifiers;
    if m.control || m.alt || m.platform || m.function {
        return false;
    }
    event
        .keystroke
        .key_char
        .as_deref()
        .is_some_and(|ch| !ch.is_empty() && !ch.chars().any(char::is_control))
}

/// Converts a UTF-16 code-unit `range` into a clamped UTF-16 range and corresponding UTF-8 slice
/// without ever splitting multi-byte characters or surrogate pairs.
pub(crate) fn slice_utf16_range(text: &str, range_utf16: Range<usize>) -> (Range<usize>, String) {
    let mut start_u16 = 0usize;
    let mut end_u16 = 0usize;
    let mut start_u8 = text.len();
    let mut end_u8 = text.len();
    let mut seen_start = false;
    let mut seen_end = false;
    let mut cur_u16 = 0usize;

    for (byte_idx, ch) in text.char_indices() {
        let ch_u16 = ch.len_utf16();
        let next_u16 = cur_u16 + ch_u16;
        if !seen_start && cur_u16 >= range_utf16.start {
            start_u16 = cur_u16;
            start_u8 = byte_idx;
            seen_start = true;
        }
        if !seen_end && cur_u16 >= range_utf16.end {
            end_u16 = cur_u16;
            end_u8 = byte_idx;
            seen_end = true;
            break;
        }
        // Snap mid-surrogate requests cleanly to the char boundary.
        if !seen_start && range_utf16.start < next_u16 {
            start_u16 = cur_u16;
            start_u8 = byte_idx;
            seen_start = true;
        }
        if !seen_end && range_utf16.end < next_u16 {
            end_u16 = next_u16;
            end_u8 = byte_idx + ch.len_utf8();
            seen_end = true;
            break;
        }
        cur_u16 = next_u16;
    }

    if !seen_start {
        start_u16 = cur_u16;
        start_u8 = text.len();
    }
    if !seen_end {
        end_u16 = cur_u16;
        end_u8 = text.len();
    }
    if end_u8 < start_u8 {
        end_u8 = start_u8;
        end_u16 = start_u16;
    }

    (start_u16..end_u16, text[start_u8..end_u8].to_string())
}

/// Computes a valid fallback IME anchor rectangle inside `element_bounds` when no terminal
/// cursor rect is active (e.g. while a modal, settings tab, or plugin input owns focus).
pub(crate) fn fallback_ime_bounds(element_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let w = f32::from(element_bounds.size.width).max(1.0);
    let h = f32::from(element_bounds.size.height).max(1.0);
    let anchor_x = f32::from(element_bounds.origin.x) + w * 0.5;
    let anchor_y = f32::from(element_bounds.origin.y) + (h * 0.3).min(80.0);
    Bounds::new(point(px(anchor_x), px(anchor_y)), size(px(2.0), px(20.0)))
}

/// Renders a crisp floating inline IME preedit composition pill anchored at the active cursor
/// rect (when available) or top-center below the titlebar for modal/plugin inputs.
pub(crate) fn render_ime_preedit_overlay(
    marked_text: &str,
    cursor_anchor: Option<Bounds<Pixels>>,
    viewport: Size<Pixels>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let vp_w = f32::from(viewport.width).max(120.0);
    let vp_h = f32::from(viewport.height).max(80.0);

    let pill = div()
        .relative()
        .overflow_hidden()
        .px(px(7.0))
        .py(px(2.0))
        .pb(px(4.0))
        .rounded(px(4.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.border)
        .text_size(px(13.0))
        .text_color(theme.text)
        .whitespace_nowrap()
        .max_w(px((vp_w - 24.0).max(80.0)))
        .truncate()
        .shadow_md()
        .child(marked_text.to_string())
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.0))
                .bg(theme.accent),
        );

    if let Some(rect) = cursor_anchor {
        let raw_x = f32::from(rect.origin.x);
        let raw_y = f32::from(rect.origin.y);
        let x = raw_x.clamp(8.0, (vp_w - 96.0).max(8.0));
        let y = raw_y.clamp(8.0, (vp_h - 32.0).max(8.0));
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .child(pill)
            .into_any_element()
    } else {
        div()
            .absolute()
            .top(px(48.0))
            .left_0()
            .right_0()
            .flex()
            .flex_row()
            .justify_center()
            .child(pill)
            .into_any_element()
    }
}

impl PawshWorkbench {
    pub fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Delegate printable character typing and IME/dead-key compositions to GPUI's
        // EntityInputHandler WITHOUT stopping propagation so each character commits once.
        if should_delegate_key_down_to_input_handler(event) {
            return;
        }

        let ks = &event.keystroke;

        // Cancel active IME preedit composition cleanly on Escape.
        if !self.ime_marked_text.is_empty() && ks.key == "escape" {
            self.ime_marked_text.clear();
            self.ime_marked_selected_utf16 = 0..0;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // 1. Core Preferences -> Terminal custom font input
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_input_focused
            && self.handle_core_font_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }

        // 2. Active plugin UI keyboard handlers (modals, command palette, sidebar filter, settings tabs)
        let plugin_handled = self.with_render_view(window, cx, |ui_ext, view, window, cx| {
            ui_ext.handle_key_down(ks, view, window, cx)
        });
        if let Some(actions) = plugin_handled {
            cx.stop_propagation();
            self.dispatch_host_actions(actions, window, cx);
            return;
        }

        // 3. Global Escape closes floating popovers -> modal overlays -> settings modal cleanly.
        if ks.key == "escape"
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            if self.state.active_popover.is_some() {
                cx.stop_propagation();
                self.set_active_popover(None, cx);
                cx.notify();
                return;
            }
            if self.state.active_overlay.is_some() {
                cx.stop_propagation();
                self.set_active_overlay(None, cx);
                cx.notify();
                return;
            }
            if self.state.settings_open {
                cx.stop_propagation();
                self.set_settings_open(false, cx);
                cx.notify();
                return;
            }
        }

        // Do not leak terminal keystrokes while a blocking modal overlay or Preferences modal is displayed.
        if self.state.active_overlay.is_some() || self.state.settings_open {
            cx.stop_propagation();
            return;
        }

        // 4. Direct passthrough to focused terminal pane (does NOT call workbench `cx.notify()`
        //    unless an IntelliSense plugin is actively subscribed!).
        if let Some(input_ev) = keystroke_to_terminal_input(ks)
            && let Some((pane_id, session_id)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            cx.stop_propagation();
            pane.update(cx, |pane, cx| {
                pane.send_input(&input_ev, cx);
            });

            if self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE)
            {
                let mut follow = VecDeque::new();
                self.broadcast_host_event(
                    &HostEvent::TerminalInputActivity {
                        session_id,
                        pane_id,
                    },
                    &mut follow,
                    window,
                    cx,
                );
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
            }
        }
    }

    /// Routes committed text from keyboard typing or IME composition through the same 4 layers
    /// as [`Self::on_key_down`]: Core font input -> active plugins -> modal guard -> focused pane.
    pub fn handle_committed_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }

        // 1. Core Preferences -> Terminal custom font input
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_input_focused
        {
            let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
            if !cleaned.is_empty() {
                self.state.terminal_ui.font_input.push_str(&cleaned);
                cx.notify();
            }
            return;
        }

        // 2. Active plugin UI text input handlers
        let plugin_handled = self.with_render_view(window, cx, |ui_ext, view, _window, _cx| {
            ui_ext.handle_text_input(text, view)
        });
        if let Some(actions) = plugin_handled {
            self.dispatch_host_actions(actions, window, cx);
            return;
        }

        // 3. Do not leak committed text into the terminal while a modal or Preferences is open.
        if self.state.active_overlay.is_some() || self.state.settings_open {
            return;
        }

        // 4. Direct passthrough to the focused terminal pane.
        if let Some((pane_id, session_id)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            let input_ev = TerminalInputEvent::Text(text.to_string());
            pane.update(cx, |pane, cx| {
                pane.send_input(&input_ev, cx);
            });
            window.invalidate_character_coordinates();

            if self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE)
            {
                let mut follow = VecDeque::new();
                self.broadcast_host_event(
                    &HostEvent::TerminalInputActivity {
                        session_id,
                        pane_id,
                    },
                    &mut follow,
                    window,
                    cx,
                );
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
            }
        }
    }

    fn handle_core_font_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if ks.modifiers.platform || ks.modifiers.control {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.font_input_focused = false;
                cx.notify();
                true
            }
            "enter" => {
                let pending = self.state.terminal_ui.font_input.trim().to_string();
                if pending.is_empty() {
                    self.state.terminal_ui.font_input_focused = false;
                    cx.notify();
                } else {
                    self.handle_core_terminal_action(
                        CoreTerminalAction::AddFontFallback(pending),
                        window,
                        cx,
                    );
                }
                true
            }
            "backspace" => {
                self.state.terminal_ui.font_input.pop();
                cx.notify();
                true
            }
            "space" => {
                self.state.terminal_ui.font_input.push(' ');
                cx.notify();
                true
            }
            _ => false,
        }
    }
}

impl EntityInputHandler for PawshWorkbench {
    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        true
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (clamped, sliced) = slice_utf16_range(&self.ime_marked_text, range_utf16);
        *adjusted_range = Some(clamped);
        Some(sliced)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = if self.ime_marked_text.is_empty() {
            0..0
        } else {
            self.ime_marked_selected_utf16.clone()
        };
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        (!self.ime_marked_text.is_empty()).then(|| 0..self.ime_marked_text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.ime_marked_text.is_empty() {
            self.ime_marked_text.clear();
            self.ime_marked_selected_utf16 = 0..0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_marked = !self.ime_marked_text.is_empty();
        self.ime_marked_text.clear();
        self.ime_marked_selected_utf16 = 0..0;
        if text.is_empty() {
            if had_marked {
                cx.notify();
            }
            return;
        }
        self.handle_committed_text(text, window, cx);
        if had_marked {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked_text.clear();
        self.ime_marked_text.push_str(new_text);
        let len_u16 = self.ime_marked_text.encode_utf16().count();
        self.ime_marked_selected_utf16 = new_selected_range_utf16.map_or(len_u16..len_u16, |r| {
            let start = r.start.min(len_u16);
            let end = r.end.min(len_u16).max(start);
            start..end
        });
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if !self.state.settings_open
            && self.state.active_overlay.is_none()
            && let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id)
        {
            let rect = pane.read(cx).cursor_rect();
            if rect.size.height > px(0.0) {
                return Some(rect);
            }
        }
        Some(fallback_ime_bounds(element_bounds))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.ime_marked_text.encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn key_down(
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
        platform: bool,
        prefer_character_input: bool,
    ) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers {
                    control: ctrl,
                    alt,
                    shift: false,
                    platform,
                    function: false,
                },
                key: key.to_string(),
                key_char: key_char.map(str::to_string),
            },
            is_held: false,
            prefer_character_input,
        }
    }

    #[test]
    fn should_delegate_key_down_distinguishes_text_from_controls_and_shortcuts() {
        assert!(should_delegate_key_down_to_input_handler(&key_down(
            "a",
            Some("a"),
            false,
            false,
            false,
            false
        )));
        assert!(should_delegate_key_down_to_input_handler(&key_down(
            "space",
            Some(" "),
            false,
            false,
            false,
            false
        )));
        assert!(should_delegate_key_down_to_input_handler(&key_down(
            "a",
            Some("á"),
            true,
            true,
            false,
            true // AltGr on Windows
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "enter", None, false, false, false, false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "escape", None, false, false, false, false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "c",
            Some("c"),
            true,
            false,
            false,
            false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "b",
            Some("b"),
            false,
            true,
            false,
            false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "k",
            Some("k"),
            false,
            false,
            true,
            false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "enter",
            Some("\r"),
            false,
            false,
            false,
            false
        )));
    }

    #[test]
    fn slice_utf16_range_handles_ascii_cjk_and_emoji_surrogate_pairs() {
        let s = "a中😀b";
        // UTF-16 layout: 'a'(0..1), '中'(1..2), '😀'(2..4), 'b'(4..5)
        assert_eq!(slice_utf16_range(s, 0..5), (0..5, "a中😀b".to_string()));
        assert_eq!(slice_utf16_range(s, 1..2), (1..2, "中".to_string()));
        assert_eq!(slice_utf16_range(s, 2..4), (2..4, "😀".to_string()));
        // Mid-surrogate range snaps cleanly without panicking.
        assert_eq!(slice_utf16_range(s, 2..3), (2..4, "😀".to_string()));
        assert_eq!(slice_utf16_range(s, 3..5), (2..5, "😀b".to_string()));
        assert_eq!(slice_utf16_range(s, 10..20), (5..5, String::new()));
    }

    #[gpui::test]
    fn workbench_entity_input_handler_tracks_preedit_bounds_and_commits_text(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::core_settings::TAB_TERMINAL;
        use gpui::AppContext as _;

        #[cfg(feature = "plugin-themes")]
        let themes_tmp_dir = {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            std::env::temp_dir().join(format!(
                "pawsh-ime-test-{}-{unique}",
                std::process::id()
            ))
        };
        #[cfg(feature = "plugin-themes")]
        let themes_tmp_dir_for_win = themes_tmp_dir.clone();

        let window = cx.open_window(size(px(1000.0), px(700.0)), move |window, cx| {
            #[cfg_attr(not(feature = "plugin-themes"), allow(unused_mut))]
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.focus_handle.focus(window, cx);

            #[cfg(feature = "plugin-themes")]
            {
                let themes_dir =
                    pawsh_plugin_themes::default_themes_dir(&themes_tmp_dir_for_win);
                let (domain, ui) = pawsh_plugin_themes::create_plugin(themes_dir);
                let plugin_id = ui.id();
                wb.plugin_host.register(domain).unwrap();
                wb.ui_extensions.register(ui);
                let _ = wb.ui_extensions.activate(
                    &plugin_id,
                    None,
                    &themes_tmp_dir_for_win,
                    window,
                    cx,
                );
            }

            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Prepare Core Settings -> Terminal font input to test live GPUI dispatch & zero double-typing.
        window
            .update(cx, |wb, _, _| {
                wb.state.settings_open = true;
                wb.state.active_settings_tab = TAB_TERMINAL.to_string();
                wb.state.terminal_ui.font_input_focused = true;
                wb.state.terminal_ui.font_input.clear();
            })
            .unwrap();

        // Plain printable keys route through the window's registered ElementInputHandler without double-typing.
        let handled_a = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("a").unwrap(), cx)
            })
            .unwrap();
        let handled_b = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("b").unwrap(), cx)
            })
            .unwrap();
        assert!(handled_a);
        assert!(handled_b);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.state.terminal_ui.font_input, "ab");
            })
            .unwrap();

        // Non-text keys still route via on_key_down with stop_propagation().
        let handled_bs = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("backspace").unwrap(), cx)
            })
            .unwrap();
        assert!(handled_bs);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.state.terminal_ui.font_input, "a");
            })
            .unwrap();

        // Preedit marking, UTF-16 selection query, bounds query, unmark cancellation, and CJK commit.
        window
            .update(cx, |wb, window, cx| {
                assert!(wb.accepts_text_input(window, cx));
                wb.replace_and_mark_text_in_range(None, "nihao你好", Some(2..5), window, cx);
                assert_eq!(wb.ime_marked_text, "nihao你好");
                assert_eq!(wb.marked_text_range(window, cx), Some(0..7));
                let sel = wb.selected_text_range(false, window, cx).unwrap();
                assert_eq!(sel.range, 2..5);
                let bounds = wb.bounds_for_range(
                    0..0,
                    Bounds::new(point(px(0.0), px(0.0)), size(px(1000.0), px(700.0))),
                    window,
                    cx,
                );
                assert!(bounds.is_some());
                wb.unmark_text(window, cx);
                assert_eq!(wb.ime_marked_text, "");
                assert_eq!(wb.marked_text_range(window, cx), None);

                wb.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
                wb.replace_text_in_range(None, "中文字体", window, cx);
                assert_eq!(wb.ime_marked_text, "");
                assert_eq!(wb.state.terminal_ui.font_input, "a中文字体");
            })
            .unwrap();

        // Themes tab must NOT treat IME text commits as theme import payloads.
        #[cfg(feature = "plugin-themes")]
        {
            window
                .update(cx, |wb, window, cx| {
                    wb.state.active_settings_tab = "themes".to_string();
                    wb.state.terminal_ui.font_input_focused = false;
                    let before_len = wb.state.terminal_ui.font_input.len();
                    let handled = wb.with_render_view(window, cx, |ui_ext, view, _, _| {
                        ui_ext.handle_text_input("{\"name\":\"not-a-theme\"}", view)
                    });
                    assert!(handled.is_none());
                    assert_eq!(wb.state.terminal_ui.font_input.len(), before_len);
                })
                .unwrap();
            let _ = std::fs::remove_dir_all(&themes_tmp_dir);
        }
    }
}
