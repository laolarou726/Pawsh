//! Linux / FreeBSD Secret Service backend via `oo7` (`org.freedesktop.secrets`).
//!
//! Uses `oo7` with `features = ["async-std", "native_crypto"]` (matching `gpui_platform_linux`
//! to avoid `oo7`'s mutual-exclusion `compile_error!` between `tokio` and `async-std`).

use super::{
    CredentialBackendKind, CredentialError, CredentialKey, CredentialReadOptions, CredentialStore,
    SecretString, VaultStatus,
};
use async_trait::async_trait;

const SCHEMA_ATTR: &str = "org.pawsh.SshCredential";
const SERVICE_ATTR: &str = "pawsh.ssh";

#[derive(Default)]
pub(crate) struct LinuxSecretServiceBackend;

fn build_attributes(key: &CredentialKey) -> Vec<(&'static str, String)> {
    vec![
        ("xdg:schema", SCHEMA_ATTR.to_string()),
        ("service", SERVICE_ATTR.to_string()),
        ("account", key.account_key()),
        ("kind", key.kind_str().to_string()),
    ]
}

fn map_oo7_error(err: oo7::Error) -> CredentialError {
    match err {
        oo7::Error::DBus(oo7::dbus::Error::Dismissed) => CredentialError::UserCanceled,
        oo7::Error::DBus(oo7::dbus::Error::ZBus(e)) => {
            CredentialError::Unavailable(format!("Secret Service D-Bus unavailable: {e}"))
        }
        other => CredentialError::Backend(other.to_string()),
    }
}

#[async_trait]
impl CredentialStore for LinuxSecretServiceBackend {
    fn backend_kind(&self) -> CredentialBackendKind {
        CredentialBackendKind::LinuxSecretService
    }

    fn backend_name(&self) -> &'static str {
        "Secret Service"
    }

    async fn probe_status(&self) -> VaultStatus {
        match oo7::Keyring::new().await {
            Ok(_) => VaultStatus {
                backend: CredentialBackendKind::LinuxSecretService,
                display_name: "Secret Service".to_string(),
                detail:
                    "Encrypted via org.freedesktop.secrets (GNOME Keyring / KWallet / Secret Portal)."
                        .to_string(),
                available: true,
                user_verification_available: true,
            },
            Err(err) => VaultStatus {
                backend: CredentialBackendKind::LinuxSecretService,
                display_name: "Secret Service".to_string(),
                detail: format!("Secret Service unavailable: {err}"),
                available: false,
                user_verification_available: false,
            },
        }
    }

    async fn get(
        &self,
        key: &CredentialKey,
        _opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError> {
        let keyring = oo7::Keyring::new().await.map_err(map_oo7_error)?;
        keyring.unlock().await.map_err(map_oo7_error)?;

        let attrs = build_attributes(key);
        let items = keyring.search_items(&attrs).await.map_err(map_oo7_error)?;
        let Some(item) = items.into_iter().next() else {
            return Ok(None);
        };

        item.unlock().await.map_err(map_oo7_error)?;
        let secret = item.secret().await.map_err(map_oo7_error)?;
        let text = if let Some(s) = secret.as_str() {
            s.to_string()
        } else {
            String::from_utf8(secret.as_bytes().to_vec())
                .map_err(|_| CredentialError::InvalidEncoding)?
        };
        Ok(Some(SecretString::new(text)))
    }

    async fn store(
        &self,
        key: &CredentialKey,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        let keyring = oo7::Keyring::new().await.map_err(map_oo7_error)?;
        keyring.unlock().await.map_err(map_oo7_error)?;

        let attrs = build_attributes(key);
        keyring
            .create_item(
                &key.display_label(),
                &attrs,
                oo7::Secret::text(secret.expose()),
                true,
            )
            .await
            .map_err(map_oo7_error)
    }

    async fn delete(&self, key: &CredentialKey) -> Result<(), CredentialError> {
        let keyring = oo7::Keyring::new().await.map_err(map_oo7_error)?;
        keyring.unlock().await.map_err(map_oo7_error)?;

        let attrs = build_attributes(key);
        keyring.delete(&attrs).await.map_err(map_oo7_error)
    }

    async fn has(&self, key: &CredentialKey) -> Result<bool, CredentialError> {
        let keyring = oo7::Keyring::new().await.map_err(map_oo7_error)?;
        let attrs = build_attributes(key);
        let items = keyring.search_items(&attrs).await.map_err(map_oo7_error)?;
        Ok(!items.is_empty())
    }
}
