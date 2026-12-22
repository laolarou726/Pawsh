//! macOS Apple Keychain backend (`Security.framework` via `objc2-security`).
//!
//! Uses `kSecClassGenericPassword` with `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`
//! (no `kSecAttrAccessControl` biometric ACLs so unsigned and ad-hoc signed local builds
//! do not fail with `errSecMissingEntitlement (-34018)`).

#![allow(
    ffi_unwind_calls,
    reason = "objc2-security binds Apple Security.framework Keychain APIs with extern \"C-unwind\" ABI"
)]

use super::{
    CredentialBackendKind, CredentialError, CredentialKey, CredentialReadOptions, CredentialStore,
    SecretString, VaultStatus, run_blocking,
};
use async_trait::async_trait;
use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType, kCFBooleanTrue};
use objc2_security::{
    SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate, errSecAuthFailed,
    errSecDuplicateItem, errSecInteractionNotAllowed, errSecItemNotFound, errSecSuccess,
    errSecUserCanceled, kSecAttrAccessible, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
    kSecAttrAccount, kSecAttrLabel, kSecAttrService, kSecClass, kSecClassGenericPassword,
    kSecMatchLimit, kSecMatchLimitOne, kSecReturnAttributes, kSecReturnData, kSecValueData,
};
use std::ptr;
use zeroize::Zeroizing;

const KEYCHAIN_SERVICE: &str = "com.pawsh.ssh";

#[derive(Default)]
pub(crate) struct AppleKeychainBackend;

fn map_os_status(status: i32, op: &str) -> CredentialError {
    match status {
        s if s == errSecUserCanceled => CredentialError::UserCanceled,
        s if s == errSecInteractionNotAllowed || s == errSecAuthFailed => {
            CredentialError::VerificationFailed(format!("Keychain {op} denied (OSStatus {s})"))
        }
        s => CredentialError::Backend(format!("Keychain {op} failed (OSStatus {s})")),
    }
}

fn store_sync(key: &CredentialKey, secret: &SecretString) -> Result<(), CredentialError> {
    let service = CFString::from_str(KEYCHAIN_SERVICE);
    let account = CFString::from_str(&key.account_key());
    let label = CFString::from_str(&key.display_label());
    let data = CFData::from_bytes(secret.expose().as_bytes());

    // SAFETY: Reading immutable constants exported by Security.framework.
    let (class_key, service_key, account_key, label_key, accessible_key, data_key) = unsafe {
        (
            kSecClass,
            kSecAttrService,
            kSecAttrAccount,
            kSecAttrLabel,
            kSecAttrAccessible,
            kSecValueData,
        )
    };
    // SAFETY: Reading immutable constants exported by Security.framework.
    let (generic_pw, when_unlocked) = unsafe {
        (
            kSecClassGenericPassword,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        )
    };

    let query = CFDictionary::<CFString, CFType>::from_slices(
        &[class_key, service_key, account_key],
        &[generic_pw, &service, &account],
    );
    let update_attrs =
        CFDictionary::<CFString, CFType>::from_slices(&[data_key, label_key], &[&data, &label]);

    // SAFETY: Dictionaries map Security attribute keys to valid CoreFoundation values.
    let status = unsafe { SecItemUpdate(query.as_opaque(), update_attrs.as_opaque()) };
    if status == errSecSuccess {
        return Ok(());
    }
    if status != errSecItemNotFound {
        return Err(map_os_status(status, "update"));
    }

    let add_attrs = CFDictionary::<CFString, CFType>::from_slices(
        &[
            class_key,
            service_key,
            account_key,
            label_key,
            accessible_key,
            data_key,
        ],
        &[generic_pw, &service, &account, &label, when_unlocked, &data],
    );

    // SAFETY: Null result pointer requests Security.framework not to return the created item.
    let add_status = unsafe { SecItemAdd(add_attrs.as_opaque(), ptr::null_mut()) };
    if add_status == errSecSuccess {
        Ok(())
    } else if add_status == errSecDuplicateItem {
        // SAFETY: Dictionaries map Security attribute keys to valid CoreFoundation values.
        let retry = unsafe { SecItemUpdate(query.as_opaque(), update_attrs.as_opaque()) };
        if retry == errSecSuccess {
            Ok(())
        } else {
            Err(map_os_status(retry, "update"))
        }
    } else {
        Err(map_os_status(add_status, "add"))
    }
}

fn get_sync(key: &CredentialKey) -> Result<Option<SecretString>, CredentialError> {
    let service = CFString::from_str(KEYCHAIN_SERVICE);
    let account = CFString::from_str(&key.account_key());

    // SAFETY: Reading immutable constants exported by CoreFoundation and Security.framework.
    let (
        true_val,
        class_key,
        service_key,
        account_key,
        return_data_key,
        match_limit_key,
        generic_pw,
        match_one,
    ) = unsafe {
        (
            kCFBooleanTrue,
            kSecClass,
            kSecAttrService,
            kSecAttrAccount,
            kSecReturnData,
            kSecMatchLimit,
            kSecClassGenericPassword,
            kSecMatchLimitOne,
        )
    };
    let true_val = true_val
        .ok_or_else(|| CredentialError::Unavailable("kCFBooleanTrue unavailable".to_string()))?;

    let query = CFDictionary::<CFString, CFType>::from_slices(
        &[
            class_key,
            service_key,
            account_key,
            return_data_key,
            match_limit_key,
        ],
        &[generic_pw, &service, &account, true_val, match_one],
    );

    let mut result: *const CFType = ptr::null();
    // SAFETY: `result` is a valid out-pointer; Security follows the Create rule on success.
    let status = unsafe { SecItemCopyMatching(query.as_opaque(), &raw mut result) };
    if status == errSecItemNotFound {
        return Ok(None);
    }
    if status != errSecSuccess {
        return Err(map_os_status(status, "read"));
    }

    let nn = ptr::NonNull::new(result.cast_mut())
        .ok_or_else(|| CredentialError::Backend("Keychain returned null item".to_string()))?;
    // SAFETY: `SecItemCopyMatching` returned an owned +1 reference following the Create rule.
    let cf_data = unsafe { CFRetained::from_raw(nn) }
        .downcast::<CFData>()
        .map_err(|_| CredentialError::Backend("Keychain item was not CFData".to_string()))?;

    let raw_bytes = Zeroizing::new(cf_data.to_vec());
    let text =
        String::from_utf8(raw_bytes.to_vec()).map_err(|_| CredentialError::InvalidEncoding)?;
    Ok(Some(SecretString::new(text)))
}

fn has_sync(key: &CredentialKey) -> Result<bool, CredentialError> {
    let service = CFString::from_str(KEYCHAIN_SERVICE);
    let account = CFString::from_str(&key.account_key());

    // SAFETY: Reading immutable constants exported by CoreFoundation and Security.framework.
    let (
        true_val,
        class_key,
        service_key,
        account_key,
        return_attrs_key,
        match_limit_key,
        generic_pw,
        match_one,
    ) = unsafe {
        (
            kCFBooleanTrue,
            kSecClass,
            kSecAttrService,
            kSecAttrAccount,
            kSecReturnAttributes,
            kSecMatchLimit,
            kSecClassGenericPassword,
            kSecMatchLimitOne,
        )
    };
    let true_val = true_val
        .ok_or_else(|| CredentialError::Unavailable("kCFBooleanTrue unavailable".to_string()))?;

    // Metadata-only query (no kSecReturnData) so secret bytes are never decrypted or returned.
    let query = CFDictionary::<CFString, CFType>::from_slices(
        &[
            class_key,
            service_key,
            account_key,
            return_attrs_key,
            match_limit_key,
        ],
        &[generic_pw, &service, &account, true_val, match_one],
    );

    let mut result: *const CFType = ptr::null();
    // SAFETY: `result` is a valid out-pointer; release any returned CF object immediately.
    let status = unsafe { SecItemCopyMatching(query.as_opaque(), &raw mut result) };
    if let Some(nn) = ptr::NonNull::new(result.cast_mut()) {
        // SAFETY: `SecItemCopyMatching` follows the Create rule, so we own this reference.
        let _owned = unsafe { CFRetained::from_raw(nn) };
    }

    if status == errSecSuccess {
        Ok(true)
    } else if status == errSecItemNotFound {
        Ok(false)
    } else {
        Err(map_os_status(status, "lookup"))
    }
}

fn delete_sync(key: &CredentialKey) -> Result<(), CredentialError> {
    let service = CFString::from_str(KEYCHAIN_SERVICE);
    let account = CFString::from_str(&key.account_key());

    // SAFETY: Reading immutable constants exported by Security.framework.
    let (class_key, service_key, account_key, generic_pw) = unsafe {
        (
            kSecClass,
            kSecAttrService,
            kSecAttrAccount,
            kSecClassGenericPassword,
        )
    };

    let query = CFDictionary::<CFString, CFType>::from_slices(
        &[class_key, service_key, account_key],
        &[generic_pw, &service, &account],
    );

    // SAFETY: Query dictionary maps Security attribute keys to valid CFString values.
    let status = unsafe { SecItemDelete(query.as_opaque()) };
    if status == errSecSuccess || status == errSecItemNotFound {
        Ok(())
    } else {
        Err(map_os_status(status, "delete"))
    }
}

#[async_trait]
impl CredentialStore for AppleKeychainBackend {
    fn backend_kind(&self) -> CredentialBackendKind {
        CredentialBackendKind::AppleKeychain
    }

    fn backend_name(&self) -> &'static str {
        "Apple Keychain"
    }

    async fn probe_status(&self) -> VaultStatus {
        VaultStatus::static_default_for_platform()
    }

    async fn get(
        &self,
        key: &CredentialKey,
        _opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError> {
        let key = key.clone();
        run_blocking(move || get_sync(&key)).await?
    }

    async fn store(
        &self,
        key: &CredentialKey,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        let key = key.clone();
        let secret = secret.clone();
        run_blocking(move || store_sync(&key, &secret)).await?
    }

    async fn delete(&self, key: &CredentialKey) -> Result<(), CredentialError> {
        let key = key.clone();
        run_blocking(move || delete_sync(&key)).await?
    }

    async fn has(&self, key: &CredentialKey) -> Result<bool, CredentialError> {
        let key = key.clone();
        run_blocking(move || has_sync(&key)).await?
    }
}
