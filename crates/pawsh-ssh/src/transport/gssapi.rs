//! Pure-Rust dynamic Kerberos / GSSAPI (`gssapi-with-mic`, RFC 4462) authentication
//! integration for `russh 0.66.2` with ZERO C/C++/libkrb5 build-time dependencies.
//!
//! Platform dynamic runtime loading (zero link-time native dependencies):
//! - **macOS**: dynamically opens `/System/Library/Frameworks/GSS.framework/GSS` via `libc::dlopen`
//!   (RFC 2744 C GSS-API ABI).
//! - **Linux / FreeBSD**: dynamically opens `libgssapi_krb5.so.2` (fallback `libgssapi_krb5.so`,
//!   `libgssapi.so.3`) via `libc::dlopen`.
//! - **Windows**: dynamically opens `Secur32.dll` via `LoadLibraryW` / `GetProcAddress` (Kerberos
//!   SSPI `AcquireCredentialsHandleW`, `InitializeSecurityContextW`, `MakeSignature`).
//!
//! When the host OS lacks a Kerberos library or the user has no active Kerberos ticket (TGT),
//! [`SystemGssapiProvider`] fails gracefully and SSH authentication falls back seamlessly to
//! SSH agent / key / password methods just like OpenSSH.

use pawsh_core::TransportError;
use russh::{GssapiAuthenticator, GssapiError, GssapiStep};
use std::sync::Arc;

/// RFC 1964 Kerberos V5 GSSAPI mechanism OID (`1.2.840.113554.1.2.2`), DER-encoded (tag + length + value)
/// for SSH wire protocol `gssapi-with-mic` (RFC 4462).
pub const KRB5_MECH_OID_DER: &[u8] = &[
    0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02,
];

/// Raw Kerberos V5 OID value bytes (`1.2.840.113554.1.2.2`, without DER tag/length) for RFC 2744 `gss_OID_desc`.
#[cfg(unix)]
const KRB5_MECH_OID_RAW: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02];

/// Raw `GSS_C_NT_HOSTBASED_SERVICE` OID value bytes (`1.2.840.113554.1.2.1.4`) for RFC 2744 `gss_import_name`.
#[cfg(unix)]
const HOSTBASED_SERVICE_OID_RAW: &[u8] =
    &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x01, 0x04];

/// Result of advancing a live [`GssapiContext`] by one token exchange step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GssapiStepOutput {
    /// Context establishment requires another round-trip; transmit `token` to the SSH server.
    Continue { token: Vec<u8> },
    /// Security context is established. `token` is the optional final output token, and
    /// `integrity_supported` indicates whether [`GssapiContext::get_mic`] must be sent (RFC 4462 §3.5).
    Complete {
        token: Option<Vec<u8>>,
        integrity_supported: bool,
    },
}

/// Stateful per-connection GSSAPI/SSPI security context for SSH `gssapi-with-mic`.
pub trait GssapiContext: Send {
    /// Advances context establishment with an optional token received from the SSH server.
    fn step(&mut self, input_token: Option<&[u8]>) -> Result<GssapiStepOutput, TransportError>;

    /// Computes a GSS-API / SSPI Message Integrity Code (MIC) over RFC 4462 userauth data.
    fn get_mic(&mut self, data: &[u8]) -> Result<Vec<u8>, TransportError>;
}

/// Extensible pure-Rust provider hook for SSH `gssapi-with-mic` (RFC 4462) authentication.
pub trait GssapiProvider: Send + Sync {
    /// Returns `true` when this provider has a live Kerberos/SSPI backend available at runtime.
    fn is_available(&self) -> bool;

    /// Returns the DER-encoded GSSAPI mechanism OIDs supported by this provider.
    fn mechanism_oids(&self) -> Vec<Vec<u8>> {
        vec![KRB5_MECH_OID_DER.to_vec()]
    }

    /// Initiates a one-shot GSSAPI initial context token for `host` (legacy helper).
    fn init_context(
        &self,
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Vec<u8>, TransportError>;

    /// Creates a stateful [`GssapiContext`] for full multi-round `gssapi-with-mic` authentication.
    fn create_context(
        &self,
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Box<dyn GssapiContext>, TransportError> {
        let _ = (host, delegate_credentials);
        Err(TransportError::Unsupported(
            "GSSAPI/Kerberos context provider is not available".to_string(),
        ))
    }
}

/// Default stub provider returning a clear unsupported error.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnsupportedGssapiProvider;

impl GssapiProvider for UnsupportedGssapiProvider {
    fn is_available(&self) -> bool {
        false
    }

    fn init_context(
        &self,
        host: &str,
        _delegate_credentials: bool,
    ) -> Result<Vec<u8>, TransportError> {
        Err(TransportError::Unsupported(format!(
            "GSSAPI/Kerberos authentication for '{host}' is not enabled in Pawsh's pure-Rust SSH build (no native libkrb5 dependency); use SSH key, OpenSSH certificate, SSH agent, or password authentication instead"
        )))
    }
}

/// Cross-platform runtime-loaded GSSAPI / Kerberos provider using dynamic OS library loading
/// (macOS `GSS.framework`, Linux `libgssapi_krb5.so.2`, Windows `Secur32.dll` SSPI) with zero
/// build-time C dependencies.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemGssapiProvider;

impl SystemGssapiProvider {
    pub fn new() -> Self {
        Self
    }

    pub fn default_provider() -> Arc<dyn GssapiProvider> {
        Arc::new(Self)
    }
}

impl GssapiProvider for SystemGssapiProvider {
    fn is_available(&self) -> bool {
        #[cfg(unix)]
        {
            unix_gssapi::is_available()
        }
        #[cfg(target_os = "windows")]
        {
            windows_sspi::is_available()
        }
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            false
        }
    }

    fn init_context(
        &self,
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Vec<u8>, TransportError> {
        let mut ctx = self.create_context(host, delegate_credentials)?;
        match ctx.step(None)? {
            GssapiStepOutput::Continue { token } => Ok(token),
            GssapiStepOutput::Complete { token, .. } => Ok(token.unwrap_or_default()),
        }
    }

    fn create_context(
        &self,
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Box<dyn GssapiContext>, TransportError> {
        #[cfg(unix)]
        {
            unix_gssapi::create_context(host, delegate_credentials)
        }
        #[cfg(target_os = "windows")]
        {
            windows_sspi::create_context(host, delegate_credentials)
        }
        #[cfg(not(any(unix, target_os = "windows")))]
        {
            let _ = (host, delegate_credentials);
            Err(TransportError::Unsupported(
                "GSSAPI/Kerberos is not supported on this platform".to_string(),
            ))
        }
    }
}

/// Error returned by [`RusshGssapiAuthenticator`] conforming to `russh`'s `GssapiAuthenticator::Error`.
#[derive(Debug, thiserror::Error)]
pub enum GssapiAuthError {
    #[error("SSH channel closed during GSSAPI authentication")]
    Send(#[from] russh::SendError),
    #[error(transparent)]
    Transport(#[from] TransportError),
}

/// RFC 2744 §3.9.1: upper 16 bits hold calling error (bits 24..31) and routine error (bits 16..23).
/// Non-zero upper bits indicate a fatal error; lower 16 bits hold supplementary info flags
/// (including `GSS_S_CONTINUE_NEEDED = 0x0001`).
#[cfg(any(unix, test))]
const RFC2744_GSS_ERROR_MASK: u32 = 0xFFFF_0000;
#[cfg(any(unix, test))]
const RFC2744_GSS_S_CONTINUE_NEEDED: u32 = 0x0000_0001;

#[cfg(any(unix, test))]
#[inline]
const fn gss_major_is_error(major: u32) -> bool {
    (major & RFC2744_GSS_ERROR_MASK) != 0
}

#[cfg(any(unix, test))]
#[inline]
const fn gss_major_continue_needed(major: u32) -> bool {
    (major & RFC2744_GSS_S_CONTINUE_NEEDED) != 0
}

/// Adapter bridging any [`GssapiContext`] into `russh 0.66.2`'s
/// [`russh::client::Handle::authenticate_gssapi_with_mic`], running blocking KDC/SSPI calls
/// inside `tokio::task::spawn_blocking` bounded by a step timeout.
pub struct RusshGssapiAuthenticator {
    offered_oids: Vec<Vec<u8>>,
    context: Option<Box<dyn GssapiContext>>,
    step_timeout: std::time::Duration,
    last_server_error: Option<String>,
}

impl RusshGssapiAuthenticator {
    pub fn new(offered_oids: Vec<Vec<u8>>, context: Box<dyn GssapiContext>) -> Self {
        Self {
            offered_oids,
            context: Some(context),
            step_timeout: crate::transport::DEFAULT_CONNECT_TIMEOUT,
            last_server_error: None,
        }
    }

    /// Overrides the per-step blocking KDC/SSPI timeout (defaults to `DEFAULT_CONNECT_TIMEOUT`).
    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.step_timeout = timeout;
        self
    }

    pub fn last_server_error(&self) -> Option<&str> {
        self.last_server_error.as_deref()
    }
}

impl GssapiAuthenticator for RusshGssapiAuthenticator {
    type Error = GssapiAuthError;

    async fn gssapi_step(
        &mut self,
        selected_mechanism: Option<Vec<u8>>,
        input_token: Option<Vec<u8>>,
        mic_data: Vec<u8>,
    ) -> Result<GssapiStep, Self::Error> {
        // RFC 4462 §3.3: client MUST verify server selected one of the advertised OIDs.
        if let Some(ref mech) = selected_mechanism
            && !self.offered_oids.iter().any(|offered| offered == mech)
        {
            return Err(GssapiAuthError::Transport(TransportError::AuthFailed(
                "SSH server selected an unadvertised GSSAPI mechanism OID".to_string(),
            )));
        }

        let mut ctx = self.context.take().ok_or_else(|| {
            GssapiAuthError::Transport(TransportError::AuthFailed(
                "GSSAPI security context is no longer active".to_string(),
            ))
        })?;

        let step_timeout = self.step_timeout;
        let timed_res = tokio::time::timeout(
            step_timeout,
            tokio::task::spawn_blocking(move || {
                let outcome = match ctx.step(input_token.as_deref()) {
                    Ok(GssapiStepOutput::Continue { token }) => Ok(GssapiStep::Continue { token }),
                    Ok(GssapiStepOutput::Complete {
                        token,
                        integrity_supported,
                    }) => {
                        if integrity_supported {
                            match ctx.get_mic(&mic_data) {
                                Ok(mic) => Ok(GssapiStep::Complete {
                                    token,
                                    mic: Some(mic),
                                }),
                                Err(err) => Err(err),
                            }
                        } else {
                            Ok(GssapiStep::Complete { token, mic: None })
                        }
                    }
                    Err(err) => Err(err),
                };
                (ctx, outcome)
            }),
        )
        .await;

        match timed_res {
            Ok(Ok((returned_ctx, outcome))) => {
                self.context = Some(returned_ctx);
                outcome.map_err(GssapiAuthError::Transport)
            }
            Ok(Err(err)) => Err(GssapiAuthError::Transport(TransportError::AuthFailed(
                format!("GSSAPI worker task failed: {err}"),
            ))),
            Err(_elapsed) => Err(GssapiAuthError::Transport(TransportError::AuthFailed(
                format!(
                    "GSSAPI Kerberos step timed out after {}ms",
                    step_timeout.as_millis()
                ),
            ))),
        }
    }

    async fn gssapi_error(&mut self, error: GssapiError) {
        let summary = match error {
            GssapiError::Status {
                major_status,
                minor_status,
                message,
            } => format!(
                "server GSSAPI error (major=0x{major_status:08x}, minor=0x{minor_status:08x}): {message}"
            ),
            GssapiError::ErrorToken(tok) => {
                format!("server GSSAPI error token ({} bytes)", tok.len())
            }
        };
        tracing::debug!(%summary, "SSH server reported GSSAPI error");
        self.last_server_error = Some(summary);
    }
}

#[cfg(unix)]
mod unix_gssapi {
    use super::{
        GssapiContext, GssapiStepOutput, HOSTBASED_SERVICE_OID_RAW, KRB5_MECH_OID_RAW,
        gss_major_continue_needed, gss_major_is_error,
    };
    use pawsh_core::TransportError;
    use std::ffi::{CStr, c_int, c_void};
    use std::ptr;
    use std::sync::OnceLock;

    const GSS_C_DELEG_FLAG: u32 = 1;
    const GSS_C_MUTUAL_FLAG: u32 = 2;
    const GSS_C_INTEG_FLAG: u32 = 32;
    const GSS_C_QOP_DEFAULT: u32 = 0;
    const GSS_C_GSS_CODE: c_int = 1;
    const GSS_C_MECH_CODE: c_int = 2;

    // Apple's `GSS.framework/Headers/gssapi.h` wraps `gss_OID_desc` and `gss_buffer_desc` in
    // `#pragma pack(push, 2)` on x86/x86_64 macOS for historical MIT Kerberos compatibility:
    // `#if defined(__APPLE__) && (defined(__ppc__) || defined(__ppc64__) || defined(__i386__) || defined(__x86_64__))`.
    // Without `packed(2)` on macOS x86_64, `GssOidDesc::elements` sits at offset 8 instead of 4,
    // causing `gss_import_name` / `gss_init_sec_context` to dereference padding bytes (SIGSEGV).
    #[cfg_attr(
        all(target_os = "macos", any(target_arch = "x86_64", target_arch = "x86")),
        repr(C, packed(2))
    )]
    #[cfg_attr(
        not(all(target_os = "macos", any(target_arch = "x86_64", target_arch = "x86"))),
        repr(C)
    )]
    pub(super) struct GssOidDesc {
        pub(super) length: u32,
        pub(super) elements: *mut c_void,
    }

    #[cfg_attr(
        all(target_os = "macos", any(target_arch = "x86_64", target_arch = "x86")),
        repr(C, packed(2))
    )]
    #[cfg_attr(
        not(all(target_os = "macos", any(target_arch = "x86_64", target_arch = "x86"))),
        repr(C)
    )]
    pub(super) struct GssBufferDesc {
        pub(super) length: usize,
        pub(super) value: *mut c_void,
    }

    type GssNameT = *mut c_void;
    type GssCtxIdT = *mut c_void;
    type GssCredIdT = *mut c_void;

    type FnImportName = unsafe extern "C" fn(
        minor: *mut u32,
        input_name_buffer: *const GssBufferDesc,
        input_name_type: *const GssOidDesc,
        output_name: *mut GssNameT,
    ) -> u32;

    type FnReleaseName = unsafe extern "C" fn(minor: *mut u32, input_name: *mut GssNameT) -> u32;

    type FnInitSecContext = unsafe extern "C" fn(
        minor: *mut u32,
        initiator_cred_handle: GssCredIdT,
        context_handle: *mut GssCtxIdT,
        target_name: GssNameT,
        mech_type: *const GssOidDesc,
        req_flags: u32,
        time_req: u32,
        input_chan_bindings: *const c_void,
        input_token: *const GssBufferDesc,
        actual_mech_type: *mut *mut GssOidDesc,
        output_token: *mut GssBufferDesc,
        ret_flags: *mut u32,
        time_rec: *mut u32,
    ) -> u32;

    type FnGetMic = unsafe extern "C" fn(
        minor: *mut u32,
        context_handle: GssCtxIdT,
        qop_req: u32,
        message_buffer: *const GssBufferDesc,
        message_token: *mut GssBufferDesc,
    ) -> u32;

    type FnReleaseBuffer = unsafe extern "C" fn(minor: *mut u32, buffer: *mut GssBufferDesc) -> u32;

    type FnDeleteSecContext = unsafe extern "C" fn(
        minor: *mut u32,
        context_handle: *mut GssCtxIdT,
        output_token: *mut GssBufferDesc,
    ) -> u32;

    type FnDisplayStatus = unsafe extern "C" fn(
        minor: *mut u32,
        status_value: u32,
        status_type: c_int,
        mech_type: *const GssOidDesc,
        message_context: *mut u32,
        status_string: *mut GssBufferDesc,
    ) -> u32;

    struct GssapiVtable {
        _lib_handle: *mut c_void,
        import_name: FnImportName,
        release_name: FnReleaseName,
        init_sec_context: FnInitSecContext,
        get_mic: FnGetMic,
        release_buffer: FnReleaseBuffer,
        delete_sec_context: FnDeleteSecContext,
        display_status: FnDisplayStatus,
    }

    // SAFETY: Loaded library function pointers are immutable for the process lifetime and safe
    // to share across threads.
    unsafe impl Send for GssapiVtable {}
    // SAFETY: Loaded library function pointers are immutable for the process lifetime.
    unsafe impl Sync for GssapiVtable {}

    static GSSAPI_LIB: OnceLock<Option<GssapiVtable>> = OnceLock::new();

    /// # Safety
    /// `handle` must be a valid `dlopen` handle and the exported symbol `name` must have the exact
    /// C ABI signature of function pointer type `F`.
    unsafe fn resolve_symbol<F: Copy>(handle: *mut c_void, name: &CStr) -> Option<F> {
        // SAFETY: `handle` is a valid `dlopen` handle and `name` is NUL-terminated.
        let sym = unsafe { libc::dlsym(handle, name.as_ptr()) };
        if sym.is_null() {
            return None;
        }
        // SAFETY: Caller guarantees the resolved RFC 2744 symbol matches function pointer type `F`.
        Some(unsafe { std::mem::transmute_copy(&sym) })
    }

    fn load_library() -> Option<&'static GssapiVtable> {
        GSSAPI_LIB
            .get_or_init(|| {
                #[cfg(target_os = "macos")]
                let candidates: &[&CStr] = &[
                    c"/System/Library/Frameworks/GSS.framework/GSS",
                    c"libgssapi_krb5.dylib",
                ];
                #[cfg(not(target_os = "macos"))]
                let candidates: &[&CStr] = &[
                    c"libgssapi_krb5.so.2",
                    c"libgssapi_krb5.so",
                    c"libgssapi.so.3",
                ];

                for &lib_name in candidates {
                    // SAFETY: `lib_name` is a static NUL-terminated C string.
                    let handle = unsafe { libc::dlopen(lib_name.as_ptr(), libc::RTLD_LAZY) };
                    if handle.is_null() {
                        continue;
                    }
                    // SAFETY: All symbols follow the standardized RFC 2744 C GSS-API ABI.
                    let resolved = unsafe {
                        (|| -> Option<GssapiVtable> {
                            Some(GssapiVtable {
                                _lib_handle: handle,
                                import_name: resolve_symbol(handle, c"gss_import_name")?,
                                release_name: resolve_symbol(handle, c"gss_release_name")?,
                                init_sec_context: resolve_symbol(handle, c"gss_init_sec_context")?,
                                get_mic: resolve_symbol(handle, c"gss_get_mic")?,
                                release_buffer: resolve_symbol(handle, c"gss_release_buffer")?,
                                delete_sec_context: resolve_symbol(
                                    handle,
                                    c"gss_delete_sec_context",
                                )?,
                                display_status: resolve_symbol(handle, c"gss_display_status")?,
                            })
                        })()
                    };
                    if let Some(vt) = resolved {
                        return Some(vt);
                    }
                    // SAFETY: `handle` failed symbol resolution and has no live references.
                    unsafe {
                        let _ = libc::dlclose(handle);
                    }
                }
                None
            })
            .as_ref()
    }

    pub(super) fn is_available() -> bool {
        load_library().is_some()
    }

    fn format_gss_error(vt: &GssapiVtable, major: u32, minor: u32) -> String {
        let mut parts = Vec::new();
        for (code, kind) in [(major, GSS_C_GSS_CODE), (minor, GSS_C_MECH_CODE)] {
            if code == 0 {
                continue;
            }
            let mut msg_ctx: u32 = 0;
            let mut disp_minor: u32 = 0;
            let mut buf = GssBufferDesc {
                length: 0,
                value: ptr::null_mut(),
            };
            // SAFETY: Pointers are valid stack locals; any returned buffer is released immediately.
            let st = unsafe {
                (vt.display_status)(
                    &raw mut disp_minor,
                    code,
                    kind,
                    ptr::null(),
                    &raw mut msg_ctx,
                    &raw mut buf,
                )
            };
            if !gss_major_is_error(st) && !buf.value.is_null() && buf.length > 0 {
                // SAFETY: `gss_display_status` populated `buf.value` with `buf.length` bytes.
                let slice =
                    unsafe { std::slice::from_raw_parts(buf.value.cast::<u8>(), buf.length) };
                let text = String::from_utf8_lossy(slice).trim().to_string();
                if !text.is_empty() {
                    parts.push(text);
                }
            }
            if !buf.value.is_null() {
                let mut rel_minor: u32 = 0;
                // SAFETY: Releases the buffer allocated by `gss_display_status`.
                unsafe {
                    let _ = (vt.release_buffer)(&raw mut rel_minor, &raw mut buf);
                }
            }
        }
        if parts.is_empty() {
            format!("GSSAPI error (major=0x{major:08x}, minor=0x{minor:08x})")
        } else {
            parts.join(": ")
        }
    }

    struct UnixGssapiContext {
        vt: &'static GssapiVtable,
        target_name: GssNameT,
        ctx_handle: GssCtxIdT,
        delegate: bool,
    }

    // SAFETY: `UnixGssapiContext` owns its `target_name` and `ctx_handle` exclusively and is only
    // moved sequentially between blocking tasks (never accessed concurrently from two threads).
    unsafe impl Send for UnixGssapiContext {}

    impl Drop for UnixGssapiContext {
        fn drop(&mut self) {
            let mut minor: u32 = 0;
            if !self.ctx_handle.is_null() {
                // SAFETY: Releases the GSSAPI context handle owned by `self`.
                unsafe {
                    let _ = (self.vt.delete_sec_context)(
                        &raw mut minor,
                        &raw mut self.ctx_handle,
                        ptr::null_mut(),
                    );
                }
            }
            if !self.target_name.is_null() {
                // SAFETY: Releases the GSSAPI imported name owned by `self`.
                unsafe {
                    let _ = (self.vt.release_name)(&raw mut minor, &raw mut self.target_name);
                }
            }
        }
    }

    pub(super) fn create_context(
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Box<dyn GssapiContext>, TransportError> {
        let vt = load_library().ok_or_else(|| {
            TransportError::Unsupported(
                "system GSSAPI/Kerberos library (GSS.framework / libgssapi_krb5) is not installed"
                    .to_string(),
            )
        })?;

        let principal = format!("host@{}", host.trim());
        let mut name_bytes = principal.into_bytes();
        let name_buf = GssBufferDesc {
            length: name_bytes.len(),
            value: name_bytes.as_mut_ptr().cast(),
        };
        let mut oid_bytes = HOSTBASED_SERVICE_OID_RAW.to_vec();
        let name_type = GssOidDesc {
            length: u32::try_from(oid_bytes.len()).unwrap_or(0),
            elements: oid_bytes.as_mut_ptr().cast(),
        };

        let mut minor: u32 = 0;
        let mut target_name: GssNameT = ptr::null_mut();
        // SAFETY: `name_buf` and `name_type` remain valid for the duration of `gss_import_name`.
        let major = unsafe {
            (vt.import_name)(
                &raw mut minor,
                &raw const name_buf,
                &raw const name_type,
                &raw mut target_name,
            )
        };
        if gss_major_is_error(major) || target_name.is_null() {
            return Err(TransportError::AuthFailed(format!(
                "GSSAPI gss_import_name failed: {}",
                format_gss_error(vt, major, minor)
            )));
        }

        Ok(Box::new(UnixGssapiContext {
            vt,
            target_name,
            ctx_handle: ptr::null_mut(),
            delegate: delegate_credentials,
        }))
    }

    impl GssapiContext for UnixGssapiContext {
        fn step(&mut self, input_token: Option<&[u8]>) -> Result<GssapiStepOutput, TransportError> {
            let mut req_flags = GSS_C_MUTUAL_FLAG | GSS_C_INTEG_FLAG;
            if self.delegate {
                req_flags |= GSS_C_DELEG_FLAG;
            }

            let mut mech_bytes = KRB5_MECH_OID_RAW.to_vec();
            let mech_oid = GssOidDesc {
                length: u32::try_from(mech_bytes.len()).unwrap_or(0),
                elements: mech_bytes.as_mut_ptr().cast(),
            };

            let mut in_copy = input_token.map(<[u8]>::to_vec);
            let in_buf = in_copy.as_mut().map(|v| GssBufferDesc {
                length: v.len(),
                value: v.as_mut_ptr().cast(),
            });
            let in_ptr = in_buf.as_ref().map_or(ptr::null(), ptr::from_ref);

            let mut out_buf = GssBufferDesc {
                length: 0,
                value: ptr::null_mut(),
            };
            let mut minor: u32 = 0;
            let mut ret_flags: u32 = 0;

            // SAFETY: All input/output descriptors remain valid during `gss_init_sec_context`;
            // any allocated `out_buf` is copied and released via `gss_release_buffer`.
            let major = unsafe {
                (self.vt.init_sec_context)(
                    &raw mut minor,
                    ptr::null_mut(),
                    &raw mut self.ctx_handle,
                    self.target_name,
                    &raw const mech_oid,
                    req_flags,
                    0,
                    ptr::null(),
                    in_ptr,
                    ptr::null_mut(),
                    &raw mut out_buf,
                    &raw mut ret_flags,
                    ptr::null_mut(),
                )
            };

            let output_bytes = if !out_buf.value.is_null() && out_buf.length > 0 {
                // SAFETY: `gss_init_sec_context` populated `out_buf.value` with `out_buf.length` bytes.
                let slice = unsafe {
                    std::slice::from_raw_parts(out_buf.value.cast::<u8>(), out_buf.length)
                };
                let copied = slice.to_vec();
                let mut rel_minor: u32 = 0;
                // SAFETY: Releases the output buffer allocated by `gss_init_sec_context`.
                unsafe {
                    let _ = (self.vt.release_buffer)(&raw mut rel_minor, &raw mut out_buf);
                }
                Some(copied)
            } else {
                if !out_buf.value.is_null() {
                    let mut rel_minor: u32 = 0;
                    // SAFETY: Releases empty non-null output buffer if allocated.
                    unsafe {
                        let _ = (self.vt.release_buffer)(&raw mut rel_minor, &raw mut out_buf);
                    }
                }
                None
            };

            if gss_major_is_error(major) {
                Err(TransportError::AuthFailed(format!(
                    "GSSAPI Kerberos context failed: {}",
                    format_gss_error(self.vt, major, minor)
                )))
            } else if gss_major_continue_needed(major) {
                Ok(GssapiStepOutput::Continue {
                    token: output_bytes.unwrap_or_default(),
                })
            } else {
                Ok(GssapiStepOutput::Complete {
                    token: output_bytes,
                    integrity_supported: (ret_flags & GSS_C_INTEG_FLAG) != 0,
                })
            }
        }

        fn get_mic(&mut self, data: &[u8]) -> Result<Vec<u8>, TransportError> {
            if self.ctx_handle.is_null() {
                return Err(TransportError::AuthFailed(
                    "GSSAPI context not established before get_mic".to_string(),
                ));
            }
            let mut msg_copy = data.to_vec();
            let msg_buf = GssBufferDesc {
                length: msg_copy.len(),
                value: msg_copy.as_mut_ptr().cast(),
            };
            let mut mic_buf = GssBufferDesc {
                length: 0,
                value: ptr::null_mut(),
            };
            let mut minor: u32 = 0;

            // SAFETY: `self.ctx_handle` is established and `msg_buf`/`mic_buf` are valid locals.
            let major = unsafe {
                (self.vt.get_mic)(
                    &raw mut minor,
                    self.ctx_handle,
                    GSS_C_QOP_DEFAULT,
                    &raw const msg_buf,
                    &raw mut mic_buf,
                )
            };

            if gss_major_is_error(major) {
                if !mic_buf.value.is_null() {
                    let mut rel_minor: u32 = 0;
                    // SAFETY: Releases any partial MIC buffer allocated on error.
                    unsafe {
                        let _ = (self.vt.release_buffer)(&raw mut rel_minor, &raw mut mic_buf);
                    }
                }
                return Err(TransportError::AuthFailed(format!(
                    "GSSAPI gss_get_mic failed: {}",
                    format_gss_error(self.vt, major, minor)
                )));
            }

            let mic = if !mic_buf.value.is_null() && mic_buf.length > 0 {
                // SAFETY: `gss_get_mic` populated `mic_buf.value` with `mic_buf.length` bytes.
                let slice = unsafe {
                    std::slice::from_raw_parts(mic_buf.value.cast::<u8>(), mic_buf.length)
                };
                let copied = slice.to_vec();
                let mut rel_minor: u32 = 0;
                // SAFETY: Releases the MIC buffer allocated by `gss_get_mic`.
                unsafe {
                    let _ = (self.vt.release_buffer)(&raw mut rel_minor, &raw mut mic_buf);
                }
                copied
            } else {
                Vec::new()
            };
            Ok(mic)
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_sspi {
    use super::{GssapiContext, GssapiStepOutput};
    use pawsh_core::TransportError;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::core::{PCSTR, PCWSTR};

    const SEC_E_OK: i32 = 0;
    const SEC_I_CONTINUE_NEEDED: i32 = 0x0009_0312;
    const SECPKG_CRED_OUTBOUND: u32 = 2;
    const SECURITY_NETWORK_DREP: u32 = 0;
    const ISC_REQ_DELEGATE: u32 = 0x0000_0001;
    const ISC_REQ_MUTUAL_AUTH: u32 = 0x0000_0002;
    const ISC_REQ_ALLOCATE_MEMORY: u32 = 0x0000_0100;
    const ISC_REQ_INTEGRITY: u32 = 0x0001_0000;
    const SECBUFFER_VERSION: u32 = 0;
    const SECBUFFER_DATA: u32 = 1;
    const SECBUFFER_TOKEN: u32 = 2;
    const SECPKG_ATTR_SIZES: u32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SecHandle {
        lower: usize,
        upper: usize,
    }

    #[repr(C)]
    struct SecBuffer {
        cb_buffer: u32,
        buffer_type: u32,
        pv_buffer: *mut c_void,
    }

    #[repr(C)]
    struct SecBufferDesc {
        ul_version: u32,
        c_buffers: u32,
        p_buffers: *mut SecBuffer,
    }

    #[repr(C)]
    #[derive(Default)]
    struct SecPkgContextSizes {
        max_token: u32,
        max_signature: u32,
        block_size: u32,
        security_trailer: u32,
    }

    type FnAcquireCredentialsHandleW = unsafe extern "system" fn(
        principal: *const u16,
        package: *const u16,
        credential_use: u32,
        logon_id: *const c_void,
        auth_data: *const c_void,
        get_key_fn: *const c_void,
        get_key_arg: *const c_void,
        credential: *mut SecHandle,
        expiry: *mut i64,
    ) -> i32;

    type FnInitializeSecurityContextW = unsafe extern "system" fn(
        credential: *const SecHandle,
        context: *const SecHandle,
        target_name: *const u16,
        context_req: u32,
        reserved1: u32,
        target_data_rep: u32,
        input: *const SecBufferDesc,
        reserved2: u32,
        new_context: *mut SecHandle,
        output: *mut SecBufferDesc,
        context_attr: *mut u32,
        expiry: *mut i64,
    ) -> i32;

    type FnMakeSignature = unsafe extern "system" fn(
        context: *const SecHandle,
        qop: u32,
        message: *mut SecBufferDesc,
        seq_no: u32,
    ) -> i32;

    type FnQueryContextAttributesW = unsafe extern "system" fn(
        context: *const SecHandle,
        attribute: u32,
        buffer: *mut c_void,
    ) -> i32;

    type FnDeleteSecurityContext = unsafe extern "system" fn(context: *const SecHandle) -> i32;
    type FnFreeCredentialsHandle = unsafe extern "system" fn(credential: *const SecHandle) -> i32;
    type FnFreeContextBuffer = unsafe extern "system" fn(buffer: *mut c_void) -> i32;

    struct SspiVtable {
        _module: HMODULE,
        acquire_cred: FnAcquireCredentialsHandleW,
        init_ctx: FnInitializeSecurityContextW,
        make_sig: FnMakeSignature,
        query_attr: FnQueryContextAttributesW,
        delete_ctx: FnDeleteSecurityContext,
        free_cred: FnFreeCredentialsHandle,
        free_buf: FnFreeContextBuffer,
    }

    // SAFETY: Loaded DLL function pointers remain valid for process lifetime.
    unsafe impl Send for SspiVtable {}
    // SAFETY: Loaded DLL function pointers remain valid for process lifetime.
    unsafe impl Sync for SspiVtable {}

    static SSPI_LIB: OnceLock<Option<SspiVtable>> = OnceLock::new();

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// # Safety
    /// `module` must be a valid loaded DLL handle and the exported symbol `name` must have the
    /// exact ABI signature of function pointer type `F`.
    unsafe fn resolve_win<F: Copy>(module: HMODULE, name: &std::ffi::CStr) -> Option<F> {
        // SAFETY: `module` is a valid loaded DLL handle and `name` is NUL-terminated.
        let sym = unsafe { GetProcAddress(module, PCSTR::from_raw(name.as_ptr().cast())) }?;
        // SAFETY: Caller guarantees the Secur32.dll export matches function pointer `F`.
        Some(unsafe { std::mem::transmute_copy(&sym) })
    }

    fn load_library() -> Option<&'static SspiVtable> {
        SSPI_LIB
            .get_or_init(|| {
                let dll = to_wide_nul("Secur32.dll");
                // SAFETY: `dll` is NUL-terminated UTF-16.
                let module = unsafe { LoadLibraryW(PCWSTR::from_raw(dll.as_ptr())) }.ok()?;
                // SAFETY: All symbols follow Windows SSPI `sspi.h` ABI.
                unsafe {
                    Some(SspiVtable {
                        _module: module,
                        acquire_cred: resolve_win(module, c"AcquireCredentialsHandleW")?,
                        init_ctx: resolve_win(module, c"InitializeSecurityContextW")?,
                        make_sig: resolve_win(module, c"MakeSignature")?,
                        query_attr: resolve_win(module, c"QueryContextAttributesW")?,
                        delete_ctx: resolve_win(module, c"DeleteSecurityContext")?,
                        free_cred: resolve_win(module, c"FreeCredentialsHandle")?,
                        free_buf: resolve_win(module, c"FreeContextBuffer")?,
                    })
                }
            })
            .as_ref()
    }

    pub(super) fn is_available() -> bool {
        load_library().is_some()
    }

    struct WindowsSspiContext {
        vt: &'static SspiVtable,
        cred: SecHandle,
        ctx: SecHandle,
        has_ctx: bool,
        target_spn: Vec<u16>,
        delegate: bool,
    }

    // SAFETY: `WindowsSspiContext` owns its SSPI handles exclusively and is moved sequentially.
    unsafe impl Send for WindowsSspiContext {}

    impl Drop for WindowsSspiContext {
        fn drop(&mut self) {
            if self.has_ctx {
                // SAFETY: Deletes the SSPI security context owned by `self`.
                unsafe {
                    let _ = (self.vt.delete_ctx)(&raw const self.ctx);
                }
            }
            // SAFETY: Releases the SSPI outbound credentials handle owned by `self`.
            unsafe {
                let _ = (self.vt.free_cred)(&raw const self.cred);
            }
        }
    }

    pub(super) fn create_context(
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Box<dyn GssapiContext>, TransportError> {
        let vt = load_library().ok_or_else(|| {
            TransportError::Unsupported("Windows Secur32.dll SSPI is unavailable".to_string())
        })?;
        let pkg = to_wide_nul("Kerberos");
        let mut cred = SecHandle::default();
        let mut expiry: i64 = 0;
        // SAFETY: `pkg` is valid NUL-terminated UTF-16; `cred` and `expiry` are valid stack outputs.
        let status = unsafe {
            (vt.acquire_cred)(
                ptr::null(),
                pkg.as_ptr(),
                SECPKG_CRED_OUTBOUND,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                &raw mut cred,
                &raw mut expiry,
            )
        };
        if status != SEC_E_OK {
            return Err(TransportError::AuthFailed(format!(
                "Windows Kerberos SSPI AcquireCredentialsHandleW failed (0x{:08x})",
                status.cast_unsigned()
            )));
        }

        Ok(Box::new(WindowsSspiContext {
            vt,
            cred,
            ctx: SecHandle::default(),
            has_ctx: false,
            target_spn: to_wide_nul(&format!("host/{}", host.trim())),
            delegate: delegate_credentials,
        }))
    }

    impl GssapiContext for WindowsSspiContext {
        fn step(&mut self, input_token: Option<&[u8]>) -> Result<GssapiStepOutput, TransportError> {
            let mut req_flags = ISC_REQ_MUTUAL_AUTH | ISC_REQ_INTEGRITY | ISC_REQ_ALLOCATE_MEMORY;
            if self.delegate {
                req_flags |= ISC_REQ_DELEGATE;
            }

            let mut in_copy = input_token.map(<[u8]>::to_vec);
            let mut in_buf = in_copy.as_mut().map(|v| SecBuffer {
                cb_buffer: u32::try_from(v.len()).unwrap_or(u32::MAX),
                buffer_type: SECBUFFER_TOKEN,
                pv_buffer: v.as_mut_ptr().cast(),
            });
            let in_desc = in_buf.as_mut().map(|b| SecBufferDesc {
                ul_version: SECBUFFER_VERSION,
                c_buffers: 1,
                p_buffers: ptr::from_mut(b),
            });

            let mut out_buf = SecBuffer {
                cb_buffer: 0,
                buffer_type: SECBUFFER_TOKEN,
                pv_buffer: ptr::null_mut(),
            };
            let mut out_desc = SecBufferDesc {
                ul_version: SECBUFFER_VERSION,
                c_buffers: 1,
                p_buffers: &raw mut out_buf,
            };

            let mut attrs: u32 = 0;
            let mut expiry: i64 = 0;
            let prev_ctx_ptr = if self.has_ctx {
                &raw const self.ctx
            } else {
                ptr::null()
            };

            // SAFETY: Descriptors and target SPN remain valid for `InitializeSecurityContextW`.
            let status = unsafe {
                (self.vt.init_ctx)(
                    &raw const self.cred,
                    prev_ctx_ptr,
                    self.target_spn.as_ptr(),
                    req_flags,
                    0,
                    SECURITY_NETWORK_DREP,
                    in_desc.as_ref().map_or(ptr::null(), ptr::from_ref),
                    0,
                    &raw mut self.ctx,
                    &raw mut out_desc,
                    &raw mut attrs,
                    &raw mut expiry,
                )
            };

            let token_bytes = if !out_buf.pv_buffer.is_null() && out_buf.cb_buffer > 0 {
                // SAFETY: SSPI allocated `out_buf.pv_buffer` of `out_buf.cb_buffer` bytes.
                let slice = unsafe {
                    std::slice::from_raw_parts(
                        out_buf.pv_buffer.cast::<u8>(),
                        out_buf.cb_buffer as usize,
                    )
                };
                let copied = slice.to_vec();
                // SAFETY: Frees the SSPI-allocated buffer.
                unsafe {
                    let _ = (self.vt.free_buf)(out_buf.pv_buffer);
                }
                Some(copied)
            } else {
                if !out_buf.pv_buffer.is_null() {
                    // SAFETY: Frees empty SSPI-allocated buffer if non-null.
                    unsafe {
                        let _ = (self.vt.free_buf)(out_buf.pv_buffer);
                    }
                }
                None
            };

            if status == SEC_E_OK {
                self.has_ctx = true;
                Ok(GssapiStepOutput::Complete {
                    token: token_bytes,
                    integrity_supported: (attrs & ISC_REQ_INTEGRITY) != 0,
                })
            } else if status == SEC_I_CONTINUE_NEEDED {
                self.has_ctx = true;
                Ok(GssapiStepOutput::Continue {
                    token: token_bytes.unwrap_or_default(),
                })
            } else {
                Err(TransportError::AuthFailed(format!(
                    "Windows Kerberos SSPI InitializeSecurityContextW failed (0x{:08x})",
                    status.cast_unsigned()
                )))
            }
        }

        fn get_mic(&mut self, data: &[u8]) -> Result<Vec<u8>, TransportError> {
            if !self.has_ctx {
                return Err(TransportError::AuthFailed(
                    "Windows SSPI context not established before MakeSignature".to_string(),
                ));
            }
            let mut sizes = SecPkgContextSizes::default();
            // SAFETY: `self.ctx` is established and `sizes` matches `SECPKG_ATTR_SIZES`.
            let q_status = unsafe {
                (self.vt.query_attr)(
                    &raw const self.ctx,
                    SECPKG_ATTR_SIZES,
                    (&raw mut sizes).cast(),
                )
            };
            if q_status != SEC_E_OK || sizes.max_signature == 0 {
                return Err(TransportError::AuthFailed(format!(
                    "Windows SSPI QueryContextAttributesW(SIZES) failed (0x{:08x})",
                    q_status.cast_unsigned()
                )));
            }

            let mut msg_copy = data.to_vec();
            let mut sig_buf = vec![0u8; sizes.max_signature as usize];
            let mut buffers = [
                SecBuffer {
                    cb_buffer: u32::try_from(msg_copy.len()).unwrap_or(u32::MAX),
                    buffer_type: SECBUFFER_DATA,
                    pv_buffer: msg_copy.as_mut_ptr().cast(),
                },
                SecBuffer {
                    cb_buffer: sizes.max_signature,
                    buffer_type: SECBUFFER_TOKEN,
                    pv_buffer: sig_buf.as_mut_ptr().cast(),
                },
            ];
            let mut desc = SecBufferDesc {
                ul_version: SECBUFFER_VERSION,
                c_buffers: 2,
                p_buffers: buffers.as_mut_ptr(),
            };

            // SAFETY: Both `msg_copy` and `sig_buf` outlive `MakeSignature`.
            let status = unsafe { (self.vt.make_sig)(&raw const self.ctx, 0, &raw mut desc, 0) };
            if status != SEC_E_OK {
                return Err(TransportError::AuthFailed(format!(
                    "Windows SSPI MakeSignature failed (0x{:08x})",
                    status.cast_unsigned()
                )));
            }
            let sig_len = (buffers[1].cb_buffer as usize).min(sig_buf.len());
            sig_buf.truncate(sig_len);
            Ok(sig_buf)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockGssapiCtx {
        step_idx: usize,
        mic_tag: Vec<u8>,
    }

    impl GssapiContext for MockGssapiCtx {
        fn step(&mut self, input_token: Option<&[u8]>) -> Result<GssapiStepOutput, TransportError> {
            self.step_idx += 1;
            if self.step_idx == 1 {
                if input_token.is_some() {
                    return Err(TransportError::AuthFailed(
                        "unexpected token on step 1".to_string(),
                    ));
                }
                Ok(GssapiStepOutput::Continue {
                    token: b"AP_REQ_TOKEN".to_vec(),
                })
            } else {
                if input_token != Some(b"AP_REP_TOKEN".as_slice()) {
                    return Err(TransportError::AuthFailed(
                        "unexpected token on step 2".to_string(),
                    ));
                }
                Ok(GssapiStepOutput::Complete {
                    token: None,
                    integrity_supported: true,
                })
            }
        }

        fn get_mic(&mut self, data: &[u8]) -> Result<Vec<u8>, TransportError> {
            let mut out = self.mic_tag.clone();
            let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
            out.extend_from_slice(&len.to_be_bytes());
            Ok(out)
        }
    }

    #[test]
    fn unsupported_gssapi_provider_reports_clear_pure_rust_error() {
        let provider = UnsupportedGssapiProvider;
        assert!(!provider.is_available());
        assert_eq!(provider.mechanism_oids(), vec![KRB5_MECH_OID_DER.to_vec()]);
        let err = provider
            .init_context("kdc.corp.internal", true)
            .unwrap_err();
        assert!(matches!(err, TransportError::Unsupported(_)));
        assert!(err.to_string().contains("pure-Rust"));
    }

    #[tokio::test]
    async fn russh_gssapi_authenticator_validates_oid_exchanges_tokens_and_computes_mic() {
        let ctx = Box::new(MockGssapiCtx {
            step_idx: 0,
            mic_tag: b"MIC:".to_vec(),
        });
        let mut auth = RusshGssapiAuthenticator::new(vec![KRB5_MECH_OID_DER.to_vec()], ctx);

        // Wrong server-selected OID MUST be rejected per RFC 4462 §3.3
        let bad_oid_err = auth
            .gssapi_step(Some(vec![0x06, 0x01, 0xFF]), None, b"mic-data".to_vec())
            .await
            .unwrap_err();
        assert!(bad_oid_err.to_string().contains("unadvertised"));

        // Step 1: valid KRB5 OID -> Continue with initial AP_REQ token
        let step1 = auth
            .gssapi_step(
                Some(KRB5_MECH_OID_DER.to_vec()),
                None,
                b"session-mic-data".to_vec(),
            )
            .await
            .unwrap();
        assert_eq!(
            step1,
            GssapiStep::Continue {
                token: b"AP_REQ_TOKEN".to_vec()
            }
        );

        // Step 2: server AP_REP token -> Complete with MIC over mic_data
        let step2 = auth
            .gssapi_step(
                None,
                Some(b"AP_REP_TOKEN".to_vec()),
                b"session-mic-data".to_vec(),
            )
            .await
            .unwrap();
        let mut expected_mic = b"MIC:".to_vec();
        expected_mic.extend_from_slice(&16u32.to_be_bytes());
        assert_eq!(
            step2,
            GssapiStep::Complete {
                token: None,
                mic: Some(expected_mic),
            }
        );

        // Server error reporting records diagnostic cleanly
        auth.gssapi_error(GssapiError::Status {
            major_status: 0x000D_0000,
            minor_status: 0x0001,
            message: "No credentials cache found".to_string(),
        })
        .await;
        assert!(
            auth.last_server_error()
                .is_some_and(|e| e.contains("No credentials cache found"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_gss_oid_desc_matches_platform_c_abi_packing() {
        use unix_gssapi::{GssBufferDesc, GssOidDesc};

        let oid_size = size_of::<GssOidDesc>();
        let elem_offset = std::mem::offset_of!(GssOidDesc, elements);
        let buf_size = size_of::<GssBufferDesc>();
        assert!(oid_size > 0 && elem_offset > 0 && buf_size > 0);

        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        {
            // Apple GSS.framework `#pragma pack(push, 2)` on x86_64: u32 (4) + ptr (8) = 12.
            assert_eq!(oid_size, 12);
            assert_eq!(elem_offset, 4);
            assert_eq!(buf_size, 16);
        }
        #[cfg(all(
            not(all(target_os = "macos", target_arch = "x86_64")),
            target_pointer_width = "64"
        ))]
        {
            assert_eq!(oid_size, 16);
            assert_eq!(elem_offset, 8);
            assert_eq!(buf_size, 16);
        }
    }

    #[test]
    fn system_gssapi_provider_probes_dynamically_and_fails_cleanly_without_kdc_ticket() {
        let provider = SystemGssapiProvider::new();
        assert_eq!(provider.mechanism_oids(), vec![KRB5_MECH_OID_DER.to_vec()]);

        if provider.is_available() {
            // Attempting a context against an invalid host without a TGT must never crash
            // and must return a clean `TransportError`.
            let _ = provider
                .init_context("nonexistent.invalid", false)
                .unwrap_err();
        } else {
            let err = provider.create_context("nonexistent.invalid", false).err();
            assert!(matches!(err, Some(TransportError::Unsupported(_))));
        }
    }

    #[test]
    fn rfc2744_major_status_mask_handles_supplementary_bits_and_errors() {
        assert!(!gss_major_is_error(0));
        assert!(!gss_major_continue_needed(0));

        // Pure CONTINUE_NEEDED
        assert!(!gss_major_is_error(RFC2744_GSS_S_CONTINUE_NEEDED));
        assert!(gss_major_continue_needed(RFC2744_GSS_S_CONTINUE_NEEDED));

        // Non-fatal supplementary info bits (e.g., GSS_S_OLD_TOKEN = 0x04) MUST NOT be fatal
        let complete_with_info = 0x0000_0004;
        assert!(!gss_major_is_error(complete_with_info));
        assert!(!gss_major_continue_needed(complete_with_info));

        let continue_with_info = RFC2744_GSS_S_CONTINUE_NEEDED | 0x0000_0008;
        assert!(!gss_major_is_error(continue_with_info));
        assert!(gss_major_continue_needed(continue_with_info));

        // Calling error (bits 24..31) and routine error (bits 16..23) MUST be fatal
        assert!(gss_major_is_error(0x000D_0000)); // GSS_S_FAILURE
        assert!(gss_major_is_error(0x0100_0000)); // GSS_S_CALL_INACCESSIBLE_READ
        assert!(gss_major_is_error(
            0x000D_0000 | RFC2744_GSS_S_CONTINUE_NEEDED
        ));
    }

    #[tokio::test]
    async fn russh_gssapi_authenticator_times_out_cleanly_on_stalled_context() {
        struct StalledGssapiCtx {
            unblock_rx: std::sync::mpsc::Receiver<()>,
        }

        impl GssapiContext for StalledGssapiCtx {
            fn step(
                &mut self,
                _input_token: Option<&[u8]>,
            ) -> Result<GssapiStepOutput, TransportError> {
                let _ = self
                    .unblock_rx
                    .recv_timeout(std::time::Duration::from_secs(5));
                Ok(GssapiStepOutput::Continue { token: Vec::new() })
            }

            fn get_mic(&mut self, _data: &[u8]) -> Result<Vec<u8>, TransportError> {
                Ok(Vec::new())
            }
        }

        let (unblock_tx, unblock_rx) = std::sync::mpsc::channel();
        let mut auth = RusshGssapiAuthenticator::new(
            vec![KRB5_MECH_OID_DER.to_vec()],
            Box::new(StalledGssapiCtx { unblock_rx }),
        )
        .with_timeout(std::time::Duration::from_millis(40));

        let err = auth
            .gssapi_step(Some(KRB5_MECH_OID_DER.to_vec()), None, b"mic".to_vec())
            .await
            .unwrap_err();
        let _ = unblock_tx.send(());
        assert!(
            matches!(
                err,
                GssapiAuthError::Transport(TransportError::AuthFailed(ref msg))
                    if msg.contains("timed out")
            ),
            "expected timeout AuthFailed on stalled KDC context, got {err:?}"
        );
    }
}
