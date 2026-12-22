//! Windows Hello (`UserConsentVerifier`) + DPAPI-encrypted Windows Credential Manager backend.
//!
//! Secrets are encrypted at rest by Windows Credential Manager (`CredWriteW` / `CredReadW` /
//! `CredDeleteW`) under the current user's DPAPI profile. Before releasing a stored secret,
//! Pawsh checks existence metadata first (to avoid spurious prompts) and then gates access
//! through Windows Hello (`IUserConsentVerifierInterop::RequestVerificationForWindowAsync` on
//! a clean COM MTA thread) whenever Windows Hello is configured and verification is enabled.

use super::{
    CredentialBackendKind, CredentialError, CredentialKey, CredentialReadOptions, CredentialStore,
    SecretString, VaultStatus, run_blocking,
};
use async_trait::async_trait;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::{ERROR_NOT_FOUND, HWND, RPC_E_CHANGED_MODE};
use windows::Win32::Security::Credentials::{
    CRED_FLAGS, CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_MAX_STRING_LENGTH, CRED_MAX_USERNAME_LENGTH,
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::WinRT::{
    IUserConsentVerifierInterop, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, factory};
use windows_future::IAsyncOperation;
use zeroize::Zeroizing;

const TARGET_PREFIX: &str = "Pawsh:ssh:";

#[derive(Default)]
pub(crate) struct WindowsHelloCredentialBackend {
    parent_hwnd: AtomicIsize,
}

impl WindowsHelloCredentialBackend {
    fn resolve_parent_hwnd(&self) -> Option<HWND> {
        let raw = self.parent_hwnd.load(Ordering::Relaxed);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: `IsWindow` safely validates whether an arbitrary HWND is still live.
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                return Some(hwnd);
            }
        }

        // SAFETY: `GetForegroundWindow` requires no special preconditions.
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() {
            let mut pid: u32 = 0;
            // SAFETY: `fg` is a non-null HWND and `pid` is a valid out-pointer.
            unsafe {
                GetWindowThreadProcessId(fg, Some(&raw mut pid));
            }
            // SAFETY: `GetCurrentProcessId` has no preconditions and returns the current process ID.
            let current_pid = unsafe { GetCurrentProcessId() };
            if pid == current_pid {
                return Some(fg);
            }
        }

        None
    }
}

/// RAII guard initializing WinRT MTA on the current thread.
struct WinRtMtaGuard {
    should_uninit: bool,
}

impl WinRtMtaGuard {
    /// Returns `Some(guard)` when the thread is in MTA (or newly initialized into MTA),
    /// or `None` if the thread is already initialized as COM STA (`RPC_E_CHANGED_MODE`).
    fn enter_mta() -> Result<Option<Self>, CredentialError> {
        // SAFETY: Calling `RoInitialize` with `RO_INIT_MULTITHREADED` is safe per thread.
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Some(Self {
                should_uninit: true,
            })),
            Err(err) if err.code() == RPC_E_CHANGED_MODE => Ok(None),
            Err(err) => Err(CredentialError::Unavailable(format!(
                "failed to initialize WinRT runtime: {err}"
            ))),
        }
    }
}

impl Drop for WinRtMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Balances our successful `RoInitialize` call on this exact thread.
            unsafe { RoUninitialize() };
        }
    }
}

/// Runs a WinRT closure strictly on a COM MTA thread so `IAsyncOperation::join()` cannot deadlock.
fn run_on_mta<F, R>(f: F) -> Result<R, CredentialError>
where
    F: FnOnce() -> Result<R, CredentialError> + Send + 'static,
    R: Send + 'static,
{
    if let Some(_guard) = WinRtMtaGuard::enter_mta()? {
        f()
    } else {
        // Current thread is STA; hop onto a short-lived MTA OS thread to safely block on WinRT.
        let handle = std::thread::Builder::new()
            .name("pawsh-win-hello".to_string())
            .spawn(move || {
                let _guard = WinRtMtaGuard::enter_mta()?.ok_or_else(|| {
                    CredentialError::Unavailable(
                        "dedicated Windows Hello thread unexpectedly entered STA".to_string(),
                    )
                })?;
                f()
            })
            .map_err(|err| {
                CredentialError::Backend(format!("failed to spawn Windows Hello thread: {err}"))
            })?;
        handle.join().map_err(|_| {
            CredentialError::Backend("Windows Hello verification thread panicked".to_string())
        })?
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HelloAvailability {
    Available,
    NotConfigured,
    DeviceNotPresent,
    DisabledByPolicy,
    DeviceBusy,
    Unavailable(String),
}

fn check_windows_hello_availability() -> HelloAvailability {
    let result = run_on_mta(|| {
        let op = UserConsentVerifier::CheckAvailabilityAsync().map_err(|err| {
            CredentialError::Unavailable(format!("Windows Hello availability check failed: {err}"))
        })?;
        op.join().map_err(|err| {
            CredentialError::Unavailable(format!("Windows Hello availability join failed: {err}"))
        })
    });

    match result {
        Ok(UserConsentVerifierAvailability::Available) => HelloAvailability::Available,
        Ok(UserConsentVerifierAvailability::NotConfiguredForUser) => {
            HelloAvailability::NotConfigured
        }
        Ok(UserConsentVerifierAvailability::DeviceNotPresent) => {
            HelloAvailability::DeviceNotPresent
        }
        Ok(UserConsentVerifierAvailability::DisabledByPolicy) => {
            HelloAvailability::DisabledByPolicy
        }
        Ok(UserConsentVerifierAvailability::DeviceBusy) => HelloAvailability::DeviceBusy,
        Ok(other) => HelloAvailability::Unavailable(format!("status code {}", other.0)),
        Err(err) => HelloAvailability::Unavailable(err.to_string()),
    }
}

fn verify_with_windows_hello(
    raw_hwnd: Option<isize>,
    reason: String,
) -> Result<(), CredentialError> {
    run_on_mta(move || {
        // 1. Check availability; gracefully fall back to DPAPI if Windows Hello isn't configured.
        let availability = match UserConsentVerifier::CheckAvailabilityAsync()
            .and_then(|op| op.join())
        {
            Ok(av) => av,
            Err(err) => {
                tracing::warn!(%err, "Windows Hello availability query failed; continuing with DPAPI");
                return Ok(());
            }
        };

        match availability {
            UserConsentVerifierAvailability::Available => {}
            UserConsentVerifierAvailability::DeviceNotPresent
            | UserConsentVerifierAvailability::NotConfiguredForUser
            | UserConsentVerifierAvailability::DisabledByPolicy => {
                tracing::debug!(
                    ?availability,
                    "Windows Hello not configured; using DPAPI vault"
                );
                return Ok(());
            }
            UserConsentVerifierAvailability::DeviceBusy => {
                return Err(CredentialError::VerificationFailed(
                    "Windows Hello device is busy".to_string(),
                ));
            }
            other => {
                tracing::debug!(?other, "Windows Hello unavailable; using DPAPI vault");
                return Ok(());
            }
        }

        // 2. Windows Hello IS available — from here on, fail closed on any error or cancellation!
        let message = HSTRING::from(reason);
        let op: IAsyncOperation<UserConsentVerificationResult> = if let Some(raw) = raw_hwnd {
            let hwnd = HWND(raw as *mut c_void);
            let interop: IUserConsentVerifierInterop =
                factory::<UserConsentVerifier, IUserConsentVerifierInterop>().map_err(|err| {
                    CredentialError::VerificationFailed(format!(
                        "failed to acquire Windows Hello window interop: {err}"
                    ))
                })?;
            // SAFETY: `hwnd` was validated via `IsWindow` right before dispatching; `message` is a valid HSTRING.
            unsafe { interop.RequestVerificationForWindowAsync(hwnd, &message) }.map_err(|err| {
                CredentialError::VerificationFailed(format!(
                    "failed to show Windows Hello prompt: {err}"
                ))
            })?
        } else {
            UserConsentVerifier::RequestVerificationAsync(&message).map_err(|err| {
                CredentialError::VerificationFailed(format!(
                    "failed to show Windows Hello prompt: {err}"
                ))
            })?
        };

        let result = op.join().map_err(|err| {
            CredentialError::VerificationFailed(format!("Windows Hello verification failed: {err}"))
        })?;

        match result {
            UserConsentVerificationResult::Verified
            | UserConsentVerificationResult::DeviceNotPresent
            | UserConsentVerificationResult::NotConfiguredForUser
            | UserConsentVerificationResult::DisabledByPolicy => Ok(()),
            UserConsentVerificationResult::Canceled => Err(CredentialError::UserCanceled),
            UserConsentVerificationResult::RetriesExhausted => {
                Err(CredentialError::VerificationFailed(
                    "Windows Hello verification failed after too many attempts".to_string(),
                ))
            }
            UserConsentVerificationResult::DeviceBusy => Err(CredentialError::VerificationFailed(
                "Windows Hello device is busy".to_string(),
            )),
            other => Err(CredentialError::VerificationFailed(format!(
                "Windows Hello returned status {}",
                other.0
            ))),
        }
    })
}

fn target_name(key: &CredentialKey) -> String {
    format!("{TARGET_PREFIX}{}", key.account_key())
}

fn to_wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn to_wide_nul_truncated(text: &str, max_utf16_units: usize) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len().min(max_utf16_units) + 1);
    for ch in text.chars() {
        let needed = ch.len_utf16();
        if out.len() + needed > max_utf16_units {
            break;
        }
        let mut buf = [0u16; 2];
        out.extend_from_slice(ch.encode_utf16(&mut buf));
    }
    out.push(0);
    out
}

fn store_sync(key: &CredentialKey, secret: &SecretString) -> Result<(), CredentialError> {
    let raw = secret.expose().as_bytes();
    let max = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;
    if raw.len() > max {
        return Err(CredentialError::SecretTooLarge {
            len: raw.len(),
            max,
        });
    }

    let secret_bytes = Zeroizing::new(raw.to_vec());
    let mut target = to_wide_nul(&target_name(key));
    let mut username = to_wide_nul_truncated(
        &key.username_hint(),
        (CRED_MAX_USERNAME_LENGTH as usize).saturating_sub(1),
    );
    let mut comment = to_wide_nul_truncated(
        &key.display_label(),
        (CRED_MAX_STRING_LENGTH as usize).saturating_sub(1),
    );

    let cred_blob_size =
        u32::try_from(secret_bytes.len()).map_err(|_| CredentialError::SecretTooLarge {
            len: secret_bytes.len(),
            max,
        })?;

    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR::from_raw(target.as_mut_ptr()),
        Comment: PWSTR::from_raw(comment.as_mut_ptr()),
        CredentialBlobSize: cred_blob_size,
        CredentialBlob: secret_bytes.as_ptr().cast_mut(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR::from_raw(username.as_mut_ptr()),
        ..CREDENTIALW::default()
    };

    // SAFETY: All pointers in `cred` remain valid and NUL-terminated for the duration of `CredWriteW`.
    unsafe { CredWriteW(&raw const cred, 0) }.map_err(|err| {
        CredentialError::Backend(format!(
            "failed to write credential to Windows Credential Manager: {err}"
        ))
    })
}

fn has_target_sync(target_utf16: &[u16]) -> Result<bool, CredentialError> {
    let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `target_utf16` is NUL-terminated; any returned buffer is freed immediately via `CredFree`.
    match unsafe {
        CredReadW(
            PCWSTR::from_raw(target_utf16.as_ptr()),
            CRED_TYPE_GENERIC,
            None,
            &raw mut cred_ptr,
        )
    } {
        Ok(()) => {
            if !cred_ptr.is_null() {
                // SAFETY: `CredReadW` succeeded and allocated `cred_ptr`, which must be released via `CredFree`.
                unsafe { CredFree(cred_ptr.cast()) };
            }
            Ok(true)
        }
        Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => Ok(false),
        Err(err) => Err(CredentialError::Backend(format!(
            "failed to check Windows Credential Manager: {err}"
        ))),
    }
}

fn read_target_sync(target_utf16: &[u16]) -> Result<Option<SecretString>, CredentialError> {
    let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `target_utf16` is NUL-terminated; any returned buffer is freed before returning.
    match unsafe {
        CredReadW(
            PCWSTR::from_raw(target_utf16.as_ptr()),
            CRED_TYPE_GENERIC,
            None,
            &raw mut cred_ptr,
        )
    } {
        Ok(()) => {}
        Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
        Err(err) => {
            return Err(CredentialError::Backend(format!(
                "failed to read credential from Windows Credential Manager: {err}"
            )));
        }
    }

    if cred_ptr.is_null() {
        return Ok(None);
    }

    // SAFETY: `CredReadW` succeeded and returned a valid `CREDENTIALW` until `CredFree`.
    let bytes = unsafe {
        let cred = &*cred_ptr;
        let slice = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
        };
        let copy = Zeroizing::new(slice.to_vec());
        CredFree(cred_ptr.cast());
        copy
    };

    let text = String::from_utf8(bytes.to_vec()).map_err(|_| CredentialError::InvalidEncoding)?;
    Ok(Some(SecretString::new(text)))
}

pub(crate) fn delete_credential_sync(key: &CredentialKey) -> Result<(), CredentialError> {
    let target = to_wide_nul(&target_name(key));
    // SAFETY: `target` is NUL-terminated.
    match unsafe { CredDeleteW(PCWSTR::from_raw(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
        Err(err) => Err(CredentialError::Backend(format!(
            "failed to delete credential from Windows Credential Manager: {err}"
        ))),
    }
}

#[async_trait]
impl CredentialStore for WindowsHelloCredentialBackend {
    fn backend_kind(&self) -> CredentialBackendKind {
        CredentialBackendKind::WindowsHello
    }

    fn backend_name(&self) -> &'static str {
        "Windows Hello"
    }

    async fn probe_status(&self) -> VaultStatus {
        let availability = match run_blocking(check_windows_hello_availability).await {
            Ok(av) => av,
            Err(err) => HelloAvailability::Unavailable(err.to_string()),
        };
        match availability {
            HelloAvailability::Available => VaultStatus {
                backend: CredentialBackendKind::WindowsHello,
                display_name: "Windows Hello & Credential Manager".to_string(),
                detail: "Protected by Windows Hello verification and DPAPI-encrypted Windows Credential Manager."
                    .to_string(),
                available: true,
                user_verification_available: true,
            },
            HelloAvailability::NotConfigured => VaultStatus {
                backend: CredentialBackendKind::WindowsCredentialManager,
                display_name: "Windows Credential Manager".to_string(),
                detail: "Encrypted with Windows DPAPI (Windows Hello is not configured on this account)."
                    .to_string(),
                available: true,
                user_verification_available: false,
            },
            HelloAvailability::DeviceNotPresent => VaultStatus {
                backend: CredentialBackendKind::WindowsCredentialManager,
                display_name: "Windows Credential Manager".to_string(),
                detail: "Encrypted with Windows DPAPI (no Windows Hello device detected)."
                    .to_string(),
                available: true,
                user_verification_available: false,
            },
            HelloAvailability::DisabledByPolicy => VaultStatus {
                backend: CredentialBackendKind::WindowsCredentialManager,
                display_name: "Windows Credential Manager".to_string(),
                detail: "Encrypted with Windows DPAPI (Windows Hello is disabled by system policy)."
                    .to_string(),
                available: true,
                user_verification_available: false,
            },
            HelloAvailability::DeviceBusy => VaultStatus {
                backend: CredentialBackendKind::WindowsHello,
                display_name: "Windows Hello & Credential Manager".to_string(),
                detail: "Windows Hello device is currently busy; Credential Manager remains available."
                    .to_string(),
                available: true,
                user_verification_available: true,
            },
            HelloAvailability::Unavailable(msg) => VaultStatus {
                backend: CredentialBackendKind::WindowsCredentialManager,
                display_name: "Windows Credential Manager".to_string(),
                detail: format!(
                    "Encrypted with Windows DPAPI (Windows Hello unavailable: {msg})."
                ),
                available: true,
                user_verification_available: false,
            },
        }
    }

    async fn get(
        &self,
        key: &CredentialKey,
        opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError> {
        let target = to_wide_nul(&target_name(key));
        let require_verification = opts.require_user_verification;
        let reason = opts
            .verification_reason
            .clone()
            .unwrap_or_else(|| key.verification_reason());
        let parent_hwnd = self.resolve_parent_hwnd().map(|h| h.0 as isize);

        run_blocking(move || {
            // Always check existence before invoking Windows Hello so unstored hosts never prompt.
            if !has_target_sync(&target)? {
                return Ok(None);
            }

            if require_verification {
                verify_with_windows_hello(parent_hwnd, reason)?;
            }

            read_target_sync(&target)
        })
        .await?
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
        run_blocking(move || delete_credential_sync(&key)).await?
    }

    async fn has(&self, key: &CredentialKey) -> Result<bool, CredentialError> {
        let target = to_wide_nul(&target_name(key));
        run_blocking(move || has_target_sync(&target)).await?
    }

    fn set_parent_window_handle(&self, raw_hwnd: isize) {
        self.parent_hwnd.store(raw_hwnd, Ordering::Relaxed);
    }
}
