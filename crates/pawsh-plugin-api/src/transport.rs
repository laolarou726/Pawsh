use crate::commands::CommandId;
use async_trait::async_trait;
use pawsh_core::{DesktopSession, SessionId, SessionTarget, SessionTransport, TransportError};

/// Extension trait implemented by transport plugins (e.g. `pawsh.ssh`, serial, container exec)
/// to construct [`SessionTransport`] instances for non-local [`SessionTarget`] schemes.
#[async_trait]
pub trait TransportProvider: Send + Sync + 'static {
    /// Transport scheme identifier handled by this provider (e.g. `"ssh"`).
    fn scheme(&self) -> &'static str;

    /// Creates a new [`SessionTransport`] for `session_id` targeting `target`.
    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError>;
}

/// Extension trait implemented by graphical remote desktop transport plugins
/// (e.g. `pawsh.vnc`, `pawsh.rdp`) to construct [`DesktopSession`] instances.
pub trait DesktopSessionProvider: Send + Sync + 'static {
    /// Transport scheme identifier handled by this provider (e.g. `"vnc"`, `"vncs"`, `"rdp"`).
    fn scheme(&self) -> &'static str;

    /// Creates a new [`DesktopSession`] for `session_id` targeting `target`.
    fn create_desktop_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn DesktopSession>, TransportError>;
}

/// Generic quick-connect candidate surfaced by transport plugins to navigation plugins
/// (such as `pawsh.command_palette` and the unified connections sidebar) with zero compile-time
/// coupling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickConnectEntry {
    pub id: String,
    pub provider_id: String,
    pub title: String,
    pub subtitle: String,
    pub badge: Option<String>,
    pub icon_path: Option<String>,
    pub color_tag: Option<String>,
    pub favorite: bool,
    /// `true` for dynamically parsed direct connection strings (e.g. `ubuntu@10.0.1.42`).
    pub is_direct: bool,
    pub target: SessionTarget,
    /// Optional command invoked to open an editor pre-populated with this specific entry
    /// (e.g. `"pawsh.rdp:edit:<profile_id>"`).
    pub edit_command: Option<CommandId>,
    /// Optional command invoked to delete this specific saved entry
    /// (e.g. `"pawsh.rdp:delete:<profile_id>"`).
    pub delete_command: Option<CommandId>,
}

/// Descriptor for a "New Connection" action contributed by an active transport plugin to
/// connection-manager menus (such as the left sidebar `+` submenu) with zero cross-plugin coupling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionCreateAction {
    /// Stable unique action identifier (e.g. `"ssh.new_host"`, `"pawsh.telnet.connect"`).
    pub id: String,
    /// Display label or i18n translation key (resolved dynamically by the host UI).
    pub label: String,
    /// Optional concise subtitle / description or i18n key shown beneath `label`.
    pub description: Option<String>,
    /// Optional SVG icon asset path (e.g. `"icons/server.svg"`, `"icons/telnet-socket.svg"`).
    pub icon_path: Option<String>,
    /// Command invoked via [`crate::HostAction::InvokeCommand`] when selected.
    pub command_id: CommandId,
    /// Optional platform-appropriate keyboard shortcut hint (e.g. `"⌘⇧H"` / `"Ctrl+Shift+H"`).
    pub shortcut_hint: Option<String>,
    /// Deterministic ordering priority (lower appears earlier in the submenu).
    pub priority: i32,
}

/// Presentation and capability metadata for a [`QuickConnectProvider`] surfaced in the
/// unified left connections sidebar (type filter chips, section headers, and active-session
/// protocol matching).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionProviderMeta {
    /// Stable provider identifier matching [`QuickConnectProvider::provider_id`].
    pub provider_id: String,
    /// Section title or i18n key (e.g. `"SSH"`, `"Telnet & Raw TCP"`, `"Serial Port"`).
    pub display_name: String,
    /// Compact label or i18n key used on sidebar connection-type filter chips.
    pub short_name: String,
    /// Optional SVG icon asset path rendered in section headers and filter chips.
    pub icon_path: Option<String>,
    /// Transport scheme IDs (`SessionTarget::transport_id`) owned by this provider
    /// (e.g. `["telnet", "tcp"]`, `["docker", "podman", "k8s"]`).
    pub transport_schemes: Vec<String>,
    /// Optional command ID invoked by the section header's quick `+` / configure button.
    pub primary_create_command: Option<CommandId>,
    /// Optional command ID invoked by the section header's refresh button (e.g. Serial / Containers).
    pub refresh_command: Option<CommandId>,
    /// Deterministic display order priority (lower appears earlier).
    pub priority: i32,
    /// Whether this provider's type filter chip should be shown even when it currently has zero
    /// saved/discovered entries (true for built-in protocol plugins; false for empty external runtimes).
    pub show_when_empty_in_filter: bool,
}

/// Implemented by transport plugins (such as `pawsh.ssh`, `pawsh.telnet`, `pawsh.serial`,
/// `pawsh.mosh`, `pawsh.containers`, `pawsh.mux`) so the Command Palette and unified connections
/// sidebar dynamically discover saved/discovered targets, direct connection strings, and
/// plugin-enabled connection creation actions.
pub trait QuickConnectProvider: Send + Sync + 'static {
    fn provider_id(&self) -> &'static str;

    /// Attempts to interpret `query` as a direct ad-hoc connection target.
    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry>;

    /// Searches saved/imported profiles matching `query`.
    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry>;

    /// Returns sidebar presentation metadata for this connection provider.
    ///
    /// Defaults to deriving a sensible descriptor from [`Self::provider_id`] so third-party or
    /// minimal providers work automatically without boilerplate.
    fn provider_meta(&self) -> ConnectionProviderMeta {
        let id = self.provider_id().to_string();
        ConnectionProviderMeta {
            display_name: id.clone(),
            short_name: id.clone(),
            icon_path: None,
            transport_schemes: vec![id.clone()],
            primary_create_command: None,
            refresh_command: None,
            priority: 100,
            show_when_empty_in_filter: false,
            provider_id: id,
        }
    }

    /// Returns one or more "New Connection" submenu actions contributed by this provider.
    ///
    /// Defaults to an empty list.
    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MinimalProvider;

    impl QuickConnectProvider for MinimalProvider {
        fn provider_id(&self) -> &'static str {
            "custom"
        }

        fn parse_direct_target(&self, _query: &str) -> Option<QuickConnectEntry> {
            None
        }

        fn search_entries(&self, _query: &str) -> Vec<QuickConnectEntry> {
            Vec::new()
        }
    }

    #[test]
    fn default_provider_meta_and_create_actions_are_backwards_compatible() {
        let p = MinimalProvider;
        let meta = p.provider_meta();
        assert_eq!(meta.provider_id, "custom");
        assert_eq!(meta.display_name, "custom");
        assert_eq!(meta.short_name, "custom");
        assert_eq!(meta.transport_schemes, vec!["custom".to_string()]);
        assert!(meta.primary_create_command.is_none());
        assert!(meta.refresh_command.is_none());
        assert!(!meta.show_when_empty_in_filter);
        assert_eq!(p.create_actions(), Vec::new());
    }
}
