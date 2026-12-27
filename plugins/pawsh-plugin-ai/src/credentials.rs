//! Strict OS Credential Store bridge for `pawsh.ai` API keys.
//!
//! API keys are stored EXCLUSIVELY in the native OS Credential Store via
//! [`pawsh_ssh::credentials::CredentialStore`] (Windows Credential Manager / Windows Hello,
//! macOS Apple Keychain, Linux Secret Service) and returned wrapped in [`Zeroizing<String>`]
//! so secrets are wiped from memory immediately after use and never written to `config.toml`
//! or logs.

use crate::config::AiProviderKind;
use pawsh_ssh::credentials::{
    CredentialError, CredentialKey, CredentialReadOptions, CredentialStore, SecretString,
    SystemCredentialStore, VaultStatus,
};
use std::sync::Arc;
use zeroize::Zeroizing;

/// Virtual host namespace used to isolate Pawsh AI API keys from SSH host passwords inside
/// the OS Credential Store.
const AI_VAULT_NAMESPACE_HOST: &str = "ai.pawsh.local";
const AI_VAULT_NAMESPACE_PORT: u16 = 443;

/// Builds the deterministic [`CredentialKey`] for an [`AiProviderKind`].
pub fn provider_credential_key(provider: AiProviderKind) -> CredentialKey {
    CredentialKey::password(
        AI_VAULT_NAMESPACE_HOST,
        AI_VAULT_NAMESPACE_PORT,
        &format!("pawsh-ai-{}", provider.slug()),
    )
}

/// Builds the deterministic [`CredentialKey`] for a configured Streamable HTTP MCP server's
/// optional bearer/header authentication secret (stored EXCLUSIVELY in OS Keychain).
pub fn mcp_server_credential_key(server_id: &str) -> CredentialKey {
    let clean: String = server_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    CredentialKey::password(
        AI_VAULT_NAMESPACE_HOST,
        AI_VAULT_NAMESPACE_PORT,
        &format!("pawsh-ai-mcp-{clean}"),
    )
}

/// Thin zeroizing wrapper over [`CredentialStore`] dedicated to BYOK AI provider API keys.
#[derive(Clone)]
pub struct AiCredentialVault {
    store: Arc<dyn CredentialStore>,
}

impl Default for AiCredentialVault {
    fn default() -> Self {
        Self::system()
    }
}

impl AiCredentialVault {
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

    #[inline]
    pub fn backend_name(&self) -> &'static str {
        self.store.backend_name()
    }

    pub async fn probe_status(&self) -> VaultStatus {
        self.store.probe_status().await
    }

    /// Metadata-only check reporting whether an API key is stored for `provider` without
    /// prompting biometric verification or returning secret bytes.
    pub async fn has_api_key(&self, provider: AiProviderKind) -> Result<bool, CredentialError> {
        if !provider.supports_api_key() {
            return Ok(false);
        }
        let key = provider_credential_key(provider);
        self.store.has(&key).await
    }

    /// Encrypts and persists `api_key` into the OS Credential Store for `provider`.
    pub async fn store_api_key(
        &self,
        provider: AiProviderKind,
        api_key: Zeroizing<String>,
    ) -> Result<(), CredentialError> {
        let trimmed = Zeroizing::new(api_key.trim().to_string());
        if trimmed.is_empty() {
            return self.delete_api_key(provider).await;
        }
        let key = provider_credential_key(provider);
        let secret = SecretString::new(trimmed.as_str());
        self.store.store(&key, &secret).await
    }

    /// Retrieves the stored API key wrapped in [`Zeroizing<String>`], or `Ok(None)` if absent.
    pub async fn get_api_key(
        &self,
        provider: AiProviderKind,
        require_os_verification: bool,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        if !provider.supports_api_key() {
            return Ok(None);
        }
        let key = provider_credential_key(provider);
        let opts = CredentialReadOptions {
            require_user_verification: require_os_verification,
            verification_reason: Some(format!("Unlock Pawsh AI API key for {}", provider.slug())),
        };
        let secret = self.store.get(&key, &opts).await?;
        Ok(secret.map(|s| Zeroizing::new(s.expose().to_string())))
    }

    /// Deletes any stored API key for `provider` (idempotent when missing).
    pub async fn delete_api_key(&self, provider: AiProviderKind) -> Result<(), CredentialError> {
        let key = provider_credential_key(provider);
        self.store.delete(&key).await
    }

    /// Metadata-only check reporting whether an auth secret is stored in OS Keychain for an MCP server.
    pub async fn has_mcp_auth_secret(&self, server_id: &str) -> Result<bool, CredentialError> {
        if server_id.trim().is_empty() {
            return Ok(false);
        }
        let key = mcp_server_credential_key(server_id);
        self.store.has(&key).await
    }

    /// Encrypts and persists an MCP Streamable HTTP auth secret exclusively in the OS Credential Store.
    pub async fn store_mcp_auth_secret(
        &self,
        server_id: &str,
        secret_value: Zeroizing<String>,
    ) -> Result<(), CredentialError> {
        if server_id.trim().is_empty() {
            return Ok(());
        }
        let trimmed = Zeroizing::new(secret_value.trim().to_string());
        if trimmed.is_empty() {
            return self.delete_mcp_auth_secret(server_id).await;
        }
        let key = mcp_server_credential_key(server_id);
        let secret = SecretString::new(trimmed.as_str());
        self.store.store(&key, &secret).await
    }

    /// Retrieves a stored MCP Streamable HTTP auth secret wrapped in [`Zeroizing<String>`].
    pub async fn get_mcp_auth_secret(
        &self,
        server_id: &str,
        require_os_verification: bool,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        if server_id.trim().is_empty() {
            return Ok(None);
        }
        let key = mcp_server_credential_key(server_id);
        let opts = CredentialReadOptions {
            require_user_verification: require_os_verification,
            verification_reason: Some(format!("Unlock Pawsh MCP server auth secret ({server_id})")),
        };
        let secret = self.store.get(&key, &opts).await?;
        Ok(secret.map(|s| Zeroizing::new(s.expose().to_string())))
    }

    /// Deletes any stored MCP Streamable HTTP auth secret (idempotent when missing).
    pub async fn delete_mcp_auth_secret(&self, server_id: &str) -> Result<(), CredentialError> {
        if server_id.trim().is_empty() {
            return Ok(());
        }
        let key = mcp_server_credential_key(server_id);
        self.store.delete(&key).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::credentials::InMemoryCredentialStore;

    #[tokio::test]
    async fn api_keys_roundtrip_strictly_through_credential_store_and_isolate_providers() {
        let mem = Arc::new(InMemoryCredentialStore::new());
        let vault = AiCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);

        assert!(!vault.has_api_key(AiProviderKind::OpenAi).await.unwrap());
        assert!(!vault.has_api_key(AiProviderKind::Anthropic).await.unwrap());

        vault
            .store_api_key(
                AiProviderKind::OpenAi,
                Zeroizing::new("  sk-test-openai-secret  ".to_string()),
            )
            .await
            .unwrap();

        assert!(vault.has_api_key(AiProviderKind::OpenAi).await.unwrap());
        assert!(!vault.has_api_key(AiProviderKind::Anthropic).await.unwrap());
        assert_eq!(mem.store_calls(), 1);

        let loaded = vault
            .get_api_key(AiProviderKind::OpenAi, false)
            .await
            .unwrap()
            .expect("key present");
        assert_eq!(loaded.as_str(), "sk-test-openai-secret");

        // Ollama never requires or stores keys in lookup path
        assert!(
            vault
                .get_api_key(AiProviderKind::Ollama, false)
                .await
                .unwrap()
                .is_none()
        );

        vault.delete_api_key(AiProviderKind::OpenAi).await.unwrap();
        assert!(!vault.has_api_key(AiProviderKind::OpenAi).await.unwrap());
        assert_eq!(mem.delete_calls(), 1);
    }
}
