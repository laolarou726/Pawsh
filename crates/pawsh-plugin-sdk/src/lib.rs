//! Guest SDK for authoring sandboxed WebAssembly external plugins for Pawsh (API v2).
//!
//! Compiles cleanly on both `wasm32-unknown-unknown` (emitting the canonical Pawsh linear-memory
//! ABI exports and `"pawsh"` imports) and native hosts (for unit testing plugin logic with
//! `cargo test`).
//!
//! See [`wit/pawsh-plugin.wit`](../wit/pawsh-plugin.wit) for the formal WIT contract.

#![no_std]

extern crate alloc;

pub mod abi;
pub mod host;
pub mod types;
pub mod ui;

pub use host::{
    add_highlight_rule, emit_toast, fs_read_file, http_request, i18n_locale, i18n_register, i18n_t,
    kv_get, kv_set, log, on_session_event, register_command, register_keybinding,
    set_declarative_panel, set_status_segment, terminal_read_scrollback, terminal_write,
    write_result_json,
};
pub use types::{
    CommandSpec, FsReadRequest, FsReadResponse, HighlightRule, HttpRequest, HttpResponse,
    KeybindingSpec, LogLevel, PLUGIN_ABI_VERSION, ScrollbackRequest, ScrollbackResponse, SdkError,
    SessionEvent, StatusAlign, StatusSegment, TerminalWriteRequest, ToastPayload, Tone,
};
pub use ui::{
    DeclarativeNode, DeclarativePanel, FormField, FormFieldKind, ListItem, PanelPlacement,
};

use alloc::string::String;

/// Trait implemented by Rust WebAssembly plugins exported via [`export_plugin!`].
pub trait PawshGuestPlugin: Default {
    /// Invoked once when Pawsh activates the plugin.
    fn init(&mut self) -> Result<(), String>;

    /// Invoked when a subscribed session lifecycle event fires.
    fn handle_event(&mut self, _event: SessionEvent) -> Result<(), String> {
        Ok(())
    }

    /// Invoked when a registered Command Palette command or declarative UI action runs.
    fn handle_command(
        &mut self,
        _command_id: &str,
        _args_json: &str,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }

    /// Invoked when Pawsh refreshes a declarative UI panel owned by this plugin.
    fn render_panel(&mut self, _panel_id: &str) -> Result<Option<DeclarativePanel>, String> {
        Ok(None)
    }
}

/// Exports the canonical Pawsh WASM Plugin ABI v2 entrypoints (`pawsh_plugin_abi_version`,
/// `pawsh_alloc`, `pawsh_dealloc`, `pawsh_init`, `pawsh_handle_event`, `pawsh_command`,
/// `pawsh_render_panel`) for a type implementing [`PawshGuestPlugin`].
///
/// On `wasm32` targets this emits the single-threaded linear-memory C ABI symbols; on native
/// targets (`cargo test`) it performs a zero-`unsafe` compile-time trait verification without
/// exposing unsound multi-threaded globals or clashing `extern "C"` symbols.
#[macro_export]
macro_rules! export_plugin {
    ($plugin_ty:ty) => {
        #[cfg(not(target_arch = "wasm32"))]
        const _: () = {
            fn _assert_pawsh_guest_plugin<T: $crate::PawshGuestPlugin + Default>() {}
            let _ = _assert_pawsh_guest_plugin::<$plugin_ty>;
        };

        #[cfg(target_arch = "wasm32")]
        mod __pawsh_plugin_exports {
            use super::*;
            use core::cell::UnsafeCell;
            use $crate::PawshGuestPlugin as _;

            type PluginType = $plugin_ty;

            struct PluginCell(UnsafeCell<Option<PluginType>>);

            // SAFETY: Compiled exclusively for `wasm32` where Pawsh's `wasmi` store executes
            // guest code strictly single-threaded inside an isolated linear memory.
            unsafe impl Sync for PluginCell {}

            static PLUGIN: PluginCell = PluginCell(UnsafeCell::new(None));

            fn with_plugin<R>(f: impl FnOnce(&mut PluginType) -> R) -> R {
                // SAFETY: Single-threaded `wasm32` guest execution; non-reentrant host callbacks.
                let slot = unsafe { &mut *PLUGIN.0.get() };
                let plugin = slot.get_or_insert_with(PluginType::default);
                f(plugin)
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn pawsh_plugin_abi_version() -> i32 {
                $crate::PLUGIN_ABI_VERSION as i32
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn pawsh_alloc(size: i32) -> i32 {
                $crate::abi::guest_alloc(size)
            }

            /// # Safety
            /// `ptr` must have been allocated by `pawsh_alloc(size)` and not yet freed.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn pawsh_dealloc(ptr: i32, size: i32) {
                // SAFETY: Forwarded to `guest_dealloc` under identical host ABI preconditions.
                unsafe { $crate::abi::guest_dealloc(ptr, size) };
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn pawsh_init() -> i32 {
                with_plugin(|plugin| match plugin.init() {
                    Ok(()) => 0,
                    Err(err) => {
                        $crate::log($crate::LogLevel::Error, &err);
                        1
                    }
                })
            }

            /// # Safety
            /// `(ptr, len)` must point to valid UTF-8 JSON bytes written by the Pawsh host.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn pawsh_handle_event(ptr: i32, len: i32) -> i32 {
                // SAFETY: Host allocates and populates `(ptr, len)` before invoking this export.
                let Some(raw_json) = (unsafe { $crate::abi::read_guest_utf8(ptr, len) }) else {
                    return 2;
                };
                let Ok(event) = serde_json::from_str::<$crate::SessionEvent>(&raw_json) else {
                    return 3;
                };
                with_plugin(|plugin| match plugin.handle_event(event) {
                    Ok(()) => 0,
                    Err(err) => {
                        $crate::log($crate::LogLevel::Error, &err);
                        1
                    }
                })
            }

            /// # Safety
            /// `(cmd_ptr, cmd_len)` and `(args_ptr, args_len)` must point to valid UTF-8 bytes.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn pawsh_command(
                cmd_ptr: i32,
                cmd_len: i32,
                args_ptr: i32,
                args_len: i32,
            ) -> i32 {
                // SAFETY: Host allocates and populates both slices before invoking this export.
                let Some(cmd_id) = (unsafe { $crate::abi::read_guest_utf8(cmd_ptr, cmd_len) })
                else {
                    return 2;
                };
                // SAFETY: Host allocates and populates args slice before invoking this export.
                let Some(args_json) = (unsafe { $crate::abi::read_guest_utf8(args_ptr, args_len) })
                else {
                    return 3;
                };
                with_plugin(|plugin| match plugin.handle_command(&cmd_id, &args_json) {
                    Ok(Some(res_json)) => match $crate::write_result_json(&res_json) {
                        Ok(()) => 0,
                        Err(err) => {
                            $crate::log(
                                $crate::LogLevel::Error,
                                &alloc::format!("write_result_json failed: {err}"),
                            );
                            4
                        }
                    },
                    Ok(None) => 0,
                    Err(err) => {
                        $crate::log($crate::LogLevel::Error, &err);
                        1
                    }
                })
            }

            /// # Safety
            /// `(panel_ptr, panel_len)` must point to valid UTF-8 panel ID bytes.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn pawsh_render_panel(panel_ptr: i32, panel_len: i32) -> i32 {
                // SAFETY: Host allocates and populates panel ID bytes before invoking this export.
                let Some(panel_id) =
                    (unsafe { $crate::abi::read_guest_utf8(panel_ptr, panel_len) })
                else {
                    return 2;
                };
                with_plugin(|plugin| match plugin.render_panel(&panel_id) {
                    Ok(Some(panel)) => match $crate::set_declarative_panel(&panel) {
                        Ok(()) => 0,
                        Err(err) => {
                            $crate::log(
                                $crate::LogLevel::Error,
                                &alloc::format!("set_declarative_panel failed: {err}"),
                            );
                            4
                        }
                    },
                    Ok(None) => 0,
                    Err(err) => {
                        $crate::log($crate::LogLevel::Error, &err);
                        1
                    }
                })
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[derive(Default)]
    struct TestGuest {
        seen_events: usize,
    }

    impl PawshGuestPlugin for TestGuest {
        fn init(&mut self) -> Result<(), String> {
            register_command(&CommandSpec::new("ext.test.ping", "Test Ping"))
                .map_err(|e| alloc::format!("{e}"))?;
            set_status_segment(&StatusSegment::new("test_seg", "OK").tone(Tone::Success))
                .map_err(|e| alloc::format!("{e}"))?;
            Ok(())
        }

        fn handle_event(&mut self, _event: SessionEvent) -> Result<(), String> {
            self.seen_events += 1;
            Ok(())
        }

        fn handle_command(
            &mut self,
            command_id: &str,
            _args_json: &str,
        ) -> Result<Option<String>, String> {
            Ok(Some(alloc::format!(
                r#"{{"cmd":"{command_id}","events":{}}}"#,
                self.seen_events
            )))
        }

        fn render_panel(&mut self, panel_id: &str) -> Result<Option<DeclarativePanel>, String> {
            Ok(Some(
                DeclarativePanel::new(panel_id, "Test Panel")
                    .push(DeclarativeNode::heading("Summary"))
                    .push(DeclarativeNode::badge("Active", Tone::Success)),
            ))
        }
    }

    export_plugin!(TestGuest);

    #[test]
    fn guest_plugin_types_and_declarative_panel_serialize_cleanly() {
        let panel = DeclarativePanel::new("uptime", "Session Uptime")
            .subtitle("Live session metrics")
            .placement(PanelPlacement::RightDrawer)
            .push(DeclarativeNode::heading("Active Sessions"))
            .push(DeclarativeNode::row(vec![
                DeclarativeNode::badge("ONLINE", Tone::Success),
                DeclarativeNode::button("btn_refresh", "Refresh", "ext.uptime.refresh"),
            ]))
            .push(DeclarativeNode::list(
                "sessions",
                vec![
                    ListItem::new("s1", "Local Shell")
                        .subtitle("/Users/dev")
                        .badge("0m", Tone::Accent),
                ],
            ))
            .push(DeclarativeNode::form(
                "note_form",
                vec![FormField::text("note", "Quick Note").placeholder("Type here...")],
                "Save",
                "ext.notes.save",
            ));

        let json = serde_json::to_string(&panel).expect("serialize panel");
        let parsed: DeclarativePanel = serde_json::from_str(&json).expect("deserialize panel");
        assert_eq!(parsed, panel);
        assert_eq!(PLUGIN_ABI_VERSION, 2);
    }

    #[test]
    fn guest_plugin_trait_and_native_stubs_work_on_host() {
        let mut guest = TestGuest::default();
        guest.init().expect("init succeeds with native stubs");
        guest
            .handle_event(SessionEvent {
                event: "session_opened".into(),
                session_id: "s-1".into(),
                transport_id: Some("local".into()),
                label: Some("Shell".into()),
                title: None,
                cwd: None,
                command: None,
                exit_code: None,
                duration_ms: None,
            })
            .expect("handle_event");
        let out = guest
            .handle_command("ext.test.ping", "{}")
            .expect("handle_command")
            .expect("result json");
        assert!(out.contains("ext.test.ping"));
        assert!(out.contains("\"events\":1"));
        let panel = guest
            .render_panel("main")
            .expect("render_panel")
            .expect("panel");
        assert_eq!(panel.nodes.len(), 2);
    }

    #[test]
    fn call_host_read_string_retries_when_buffer_is_small() {
        let payload = b"hello-resized-pawsh-payload";
        let mut calls = 0usize;
        let out = abi::call_host_read_string(
            |dst| {
                calls += 1;
                if dst.len() < payload.len() {
                    return -i32::try_from(payload.len()).expect("len");
                }
                dst[..payload.len()].copy_from_slice(payload);
                i32::try_from(payload.len()).expect("written")
            },
            4,
        )
        .expect("read string");
        assert_eq!(out, "hello-resized-pawsh-payload");
        assert_eq!(calls, 1);

        let big_payload = "x".repeat(120);
        let mut big_calls = 0usize;
        let big_out = abi::call_host_read_string(
            |dst| {
                big_calls += 1;
                if dst.len() < big_payload.len() {
                    return -i32::try_from(big_payload.len()).expect("len");
                }
                dst[..big_payload.len()].copy_from_slice(big_payload.as_bytes());
                i32::try_from(big_payload.len()).expect("written")
            },
            64,
        )
        .expect("read big string");
        assert_eq!(big_out, big_payload);
        assert_eq!(big_calls, 2);
    }
}
