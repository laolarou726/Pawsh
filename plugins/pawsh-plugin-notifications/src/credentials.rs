//! Strict OS Credential Store bridge for `pawsh.notifications` remote push channel secrets.
//!
//! ALL remote push credentials — ntfy bearer tokens, Generic Webhook auth tokens/secrets,
//! Slack Incoming Webhook URLs, and Telegram Bot Tokens — are stored **EXCLUSIVELY** in the
//! native OS Credential Store via [`pawsh_ssh::credentials::CredentialStore`] (Windows
//! Credential Manager / Windows Hello, macOS Apple Keychain, Linux Secret Service).
//!
//! Secrets are returned wrapped in [`Zeroizing<String>`] so sensitive memory is wiped
//! immediately on drop, and are NEVER written to `config.toml`, plugin settings JSON, or logs.

use pawsh_ssh::credentials::{
    CredentialError, CredentialKey, CredentialReadOptions, CredentialStore, SecretString,
    SystemCredentialStore, VaultStatus,
};
use std::fmt;
use std::sync::Arc;
use zeroize::Zeroizing;

/// Virtual host namespace isolating notification push credentials inside the OS Credential Store.
const NOTIFICATIONS_VAULT_HOST: &str = "notifications.pawsh.local";
const NOTIFICATIONS_VAULT_PORT: u16 = 443;

/// Identifies one of the 4 keychain-backed remote push secret slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PushSecretSlot {
    /// Optional Bearer token for ntfy (`Authorization: Bearer <token>`).
    NtfyToken,
    /// Optional auth header token/secret for Generic Webhook.
    WebhookAuthToken,
    /// Slack Incoming Webhook URL (contains embedded secret token; stored ONLY in OS keychain).
    SlackWebhookUrl,
    /// Telegram Bot Token used for `https://api.telegram.org/bot<token>/sendMessage`.
    TelegramBotToken,
}

impl PushSecretSlot {
    pub const ALL: [Self; 4] = [
        Self::NtfyToken,
        Self::WebhookAuthToken,
        Self::SlackWebhookUrl,
        Self::TelegramBotToken,
    ];

    /// Stable account slug inside the OS keychain namespace.
    #[inline]
    pub const fn account_slug(self) -> &'static str {
        match self {
            Self::NtfyToken => "pawsh-notif-ntfy-token",
            Self::WebhookAuthToken => "pawsh-notif-webhook-auth-token",
            Self::SlackWebhookUrl => "pawsh-notif-slack-webhook-url",
            Self::TelegramBotToken => "pawsh-notif-telegram-bot-token",
        }
    }

    /// Human-readable description used in OS keychain unlock prompts.
    #[inline]
    pub const fn unlock_reason(self) -> &'static str {
        match self {
            Self::NtfyToken => "Unlock Pawsh ntfy notification token",
            Self::WebhookAuthToken => "Unlock Pawsh webhook notification auth secret",
            Self::SlackWebhookUrl => "Unlock Pawsh Slack incoming webhook URL",
            Self::TelegramBotToken => "Unlock Pawsh Telegram bot token",
        }
    }
}

/// Builds the deterministic [`CredentialKey`] for a [`PushSecretSlot`].
pub fn push_credential_key(slot: PushSecretSlot) -> CredentialKey {
    CredentialKey::password(
        NOTIFICATIONS_VAULT_HOST,
        NOTIFICATIONS_VAULT_PORT,
        slot.account_slug(),
    )
}

/// Non-secret presence flags reporting which remote push credentials are currently saved in the
/// OS keychain (safe to hold in UI state and render in Settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PushCredentialPresence {
    pub ntfy_token: bool,
    pub webhook_auth_token: bool,
    pub slack_webhook_url: bool,
    pub telegram_bot_token: bool,
}

impl PushCredentialPresence {
    #[inline]
    pub const fn has(self, slot: PushSecretSlot) -> bool {
        match slot {
            PushSecretSlot::NtfyToken => self.ntfy_token,
            PushSecretSlot::WebhookAuthToken => self.webhook_auth_token,
            PushSecretSlot::SlackWebhookUrl => self.slack_webhook_url,
            PushSecretSlot::TelegramBotToken => self.telegram_bot_token,
        }
    }

    pub fn set(&mut self, slot: PushSecretSlot, present: bool) {
        match slot {
            PushSecretSlot::NtfyToken => self.ntfy_token = present,
            PushSecretSlot::WebhookAuthToken => self.webhook_auth_token = present,
            PushSecretSlot::SlackWebhookUrl => self.slack_webhook_url = present,
            PushSecretSlot::TelegramBotToken => self.telegram_bot_token = present,
        }
    }
}

/// Thin zeroizing wrapper over [`CredentialStore`] dedicated to `pawsh.notifications` push secrets.
#[derive(Clone)]
pub struct NotificationsCredentialVault {
    store: Arc<dyn CredentialStore>,
}

impl fmt::Debug for NotificationsCredentialVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationsCredentialVault")
            .field("backend", &self.store.backend_name())
            .finish()
    }
}

impl Default for NotificationsCredentialVault {
    fn default() -> Self {
        Self::system()
    }
}

impl NotificationsCredentialVault {
    /// Uses Pawsh's native OS [`SystemCredentialStore`] (zero I/O on construction).
    pub fn system() -> Self {
        Self {
            store: SystemCredentialStore::default_store(),
        }
    }

    /// Injects a custom [`CredentialStore`] (e.g. `InMemoryCredentialStore` for tests).
    pub fn with_store(store: Arc<dyn CredentialStore>) -> Self {
        Self { store }
    }

    /// Creates an isolated in-memory vault backed by [`pawsh_ssh::credentials::InMemoryCredentialStore`]
    /// for deterministic headless tests without touching the host OS keychain.
    pub fn in_memory() -> Self {
        Self::with_store(Arc::new(
            pawsh_ssh::credentials::InMemoryCredentialStore::new(),
        ))
    }

    #[inline]
    pub fn backend_name(&self) -> &'static str {
        self.store.backend_name()
    }

    pub async fn probe_status(&self) -> VaultStatus {
        self.store.probe_status().await
    }

    /// Metadata-only presence check without returning secret bytes.
    pub async fn has_secret(&self, slot: PushSecretSlot) -> Result<bool, CredentialError> {
        let key = push_credential_key(slot);
        self.store.has(&key).await
    }

    /// Probes non-secret presence for all 4 push credential slots.
    pub async fn probe_all_slots(&self) -> Result<PushCredentialPresence, CredentialError> {
        let mut presence = PushCredentialPresence::default();
        for slot in PushSecretSlot::ALL {
            presence.set(slot, self.has_secret(slot).await?);
        }
        Ok(presence)
    }

    /// Encrypts and persists `secret_value` into the OS keychain for `slot`.
    /// Passing an empty/whitespace-only secret removes the stored entry cleanly.
    pub async fn store_secret(
        &self,
        slot: PushSecretSlot,
        secret_value: Zeroizing<String>,
    ) -> Result<(), CredentialError> {
        let trimmed = Zeroizing::new(secret_value.trim().to_string());
        if trimmed.is_empty() {
            return self.delete_secret(slot).await;
        }
        let key = push_credential_key(slot);
        let secret = SecretString::new(trimmed.as_str());
        self.store.store(&key, &secret).await
    }

    /// Retrieves a stored push secret wrapped in [`Zeroizing<String>`], or `Ok(None)` if absent.
    pub async fn get_secret(
        &self,
        slot: PushSecretSlot,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        let key = push_credential_key(slot);
        let opts = CredentialReadOptions {
            require_user_verification: false,
            verification_reason: Some(slot.unlock_reason().to_string()),
        };
        let secret = self.store.get(&key, &opts).await?;
        Ok(secret.map(|s| Zeroizing::new(s.expose().to_string())))
    }

    /// Deletes any stored secret for `slot` (idempotent when missing).
    pub async fn delete_secret(&self, slot: PushSecretSlot) -> Result<(), CredentialError> {
        let key = push_credential_key(slot);
        self.store.delete(&key).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::credentials::InMemoryCredentialStore;

    #[tokio::test]
    async fn all_four_push_secret_slots_roundtrip_and_isolate_strictly_in_keychain() {
        let mem = Arc::new(InMemoryCredentialStore::new());
        let vault =
            NotificationsCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);

        let initial = vault.probe_all_slots().await.unwrap();
        assert_eq!(initial, PushCredentialPresence::default());

        vault
            .store_secret(
                PushSecretSlot::NtfyToken,
                Zeroizing::new("  tk_ntfy_secret_123  ".to_string()),
            )
            .await
            .unwrap();
        vault
            .store_secret(
                PushSecretSlot::WebhookAuthToken,
                Zeroizing::new("whsec_live_987654".to_string()),
            )
            .await
            .unwrap();
        vault
            .store_secret(
                PushSecretSlot::SlackWebhookUrl,
                Zeroizing::new("https://hooks.slack.com/services/T000/B000/XXXX".to_string()),
            )
            .await
            .unwrap();
        vault
            .store_secret(
                PushSecretSlot::TelegramBotToken,
                Zeroizing::new("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11".to_string()),
            )
            .await
            .unwrap();

        let presence = vault.probe_all_slots().await.unwrap();
        assert!(presence.ntfy_token);
        assert!(presence.webhook_auth_token);
        assert!(presence.slack_webhook_url);
        assert!(presence.telegram_bot_token);
        assert_eq!(mem.store_calls(), 4);

        assert_eq!(
            vault
                .get_secret(PushSecretSlot::NtfyToken)
                .await
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("tk_ntfy_secret_123")
        );
        assert_eq!(
            vault
                .get_secret(PushSecretSlot::SlackWebhookUrl)
                .await
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("https://hooks.slack.com/services/T000/B000/XXXX")
        );
        assert_eq!(
            vault
                .get_secret(PushSecretSlot::TelegramBotToken)
                .await
                .unwrap()
                .as_deref()
                .map(String::as_str),
            Some("123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11")
        );

        // Storing whitespace deletes the slot cleanly.
        vault
            .store_secret(PushSecretSlot::NtfyToken, Zeroizing::new("   ".to_string()))
            .await
            .unwrap();
        assert!(!vault.has_secret(PushSecretSlot::NtfyToken).await.unwrap());
        assert!(
            vault
                .has_secret(PushSecretSlot::SlackWebhookUrl)
                .await
                .unwrap()
        );

        // Debug output never leaks secret values.
        let dbg = format!("{vault:?}");
        assert!(!dbg.contains("hooks.slack.com"));
        assert!(!dbg.contains("ABC-DEF"));
    }
}
