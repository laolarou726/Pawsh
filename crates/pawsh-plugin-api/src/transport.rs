use async_trait::async_trait;
use pawsh_core::{SessionId, SessionTarget, SessionTransport, TransportError};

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

/// Generic quick-connect candidate surfaced by transport plugins to navigation plugins
/// (such as `pawsh.command_palette`) with zero compile-time coupling.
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
}

/// Implemented by transport plugins (such as `pawsh.ssh`) so the Command Palette
/// dynamically discovers saved/imported hosts and direct connection strings.
pub trait QuickConnectProvider: Send + Sync + 'static {
    fn provider_id(&self) -> &'static str;

    /// Attempts to interpret `query` as a direct ad-hoc connection target.
    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry>;

    /// Searches saved/imported profiles matching `query`.
    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry>;
}
