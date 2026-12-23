//! Pure-Rust MS-RDPECLIP (`CLIPRDR`) static virtual channel backend for Pawsh.
//!
//! Features:
//! - Bidirectional `CF_UNICODETEXT` (UTF-16LE + NUL) and `CF_TEXT` sync
//! - Live mid-session directional gating (`Bidirectional`, `LocalToRemote`, `RemoteToLocal`, `Disabled`)
//! - Strict `16 MiB` reassembly DoS cap (`max_message_size`)
//! - Echo-loop suppression via SHA-256 content digest tracking

use ironrdp_cliprdr::backend::{ClipboardMessage, CliprdrBackend};
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_core::{IntoOwned as _, impl_as_any};
use parking_lot::Mutex;
use pawsh_core::DesktopClipboardMode;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use tokio::sync::mpsc;

/// Hard safety limit on reassembled clipboard messages (`16 MiB`).
pub const MAX_CLIPBOARD_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum UTF-8 byte length forwarded to/from the clipboard (`4 MiB`).
pub const MAX_CLIPBOARD_TEXT_BYTES: usize = 4 * 1024 * 1024;

/// Shared clipboard state accessed by both [`PawshCliprdrBackend`] (inside `ActiveStage`)
/// and the async RDP session worker.
pub struct RdpClipboardShared {
    mode: AtomicU8,
    ready: AtomicBool,
    local_text: Mutex<Option<String>>,
    last_received_hash: Mutex<Option<[u8; 32]>>,
    last_sent_hash: Mutex<Option<[u8; 32]>>,
    pending_remote_format: Mutex<Option<ClipboardFormatId>>,
    /// Outbound CLIPRDR actions to drive `CliprdrClient` from the session worker.
    clip_tx: mpsc::UnboundedSender<ClipboardMessage>,
    /// Callback delivering freshly received remote clipboard text to Pawsh/GPUI.
    on_remote_text: Box<dyn Fn(String) + Send + Sync>,
}

impl std::fmt::Debug for RdpClipboardShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdpClipboardShared")
            .field("mode", &self.mode())
            .field("ready", &self.is_ready())
            .field("has_local_text", &self.local_text.lock().is_some())
            .finish_non_exhaustive()
    }
}

impl RdpClipboardShared {
    pub fn new(
        initial_mode: DesktopClipboardMode,
        clip_tx: mpsc::UnboundedSender<ClipboardMessage>,
        on_remote_text: impl Fn(String) + Send + Sync + 'static,
    ) -> Self {
        Self {
            mode: AtomicU8::new(mode_to_u8(initial_mode)),
            ready: AtomicBool::new(false),
            local_text: Mutex::new(None),
            last_received_hash: Mutex::new(None),
            last_sent_hash: Mutex::new(None),
            pending_remote_format: Mutex::new(None),
            clip_tx,
            on_remote_text: Box::new(on_remote_text),
        }
    }

    #[inline]
    pub fn mode(&self) -> DesktopClipboardMode {
        u8_to_mode(self.mode.load(Ordering::Acquire))
    }

    #[inline]
    pub fn set_mode(&self, mode: DesktopClipboardMode) {
        self.mode.store(mode_to_u8(mode), Ordering::Release);
    }

    #[inline]
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    #[inline]
    pub fn allows_local_to_remote(&self) -> bool {
        matches!(
            self.mode(),
            DesktopClipboardMode::Bidirectional | DesktopClipboardMode::LocalToRemote
        )
    }

    #[inline]
    pub fn allows_remote_to_local(&self) -> bool {
        matches!(
            self.mode(),
            DesktopClipboardMode::Bidirectional | DesktopClipboardMode::RemoteToLocal
        )
    }

    /// Announces new local clipboard text to the remote desktop if allowed by live mode
    /// and not an echo of text just received from the remote peer.
    pub fn offer_local_text(&self, text: String) -> bool {
        if !self.allows_local_to_remote()
            || text.is_empty()
            || text.len() > MAX_CLIPBOARD_TEXT_BYTES
        {
            return false;
        }
        let digest = sha256_bytes(text.as_bytes());
        if self.last_received_hash.lock().as_ref() == Some(&digest) {
            // Suppress echo loop when GPUI writes remote text into the OS clipboard.
            return false;
        }
        *self.last_sent_hash.lock() = Some(digest);
        *self.local_text.lock() = Some(text);
        if self.is_ready() {
            let formats = vec![
                ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
            ];
            let _ = self
                .clip_tx
                .send(ClipboardMessage::SendInitiateCopy(formats));
            return true;
        }
        false
    }
}

/// [`CliprdrBackend`] implementation bridged cleanly to [`RdpClipboardShared`].
#[derive(Debug)]
pub struct PawshCliprdrBackend {
    shared: Arc<RdpClipboardShared>,
    temp_dir: String,
}

impl_as_any!(PawshCliprdrBackend);

impl PawshCliprdrBackend {
    pub fn new(shared: Arc<RdpClipboardShared>) -> Self {
        Self {
            shared,
            temp_dir: std::env::temp_dir().to_string_lossy().into_owned(),
        }
    }
}

impl CliprdrBackend for PawshCliprdrBackend {
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_CLIPBOARD_MESSAGE_BYTES)
    }

    fn temporary_directory(&self) -> &str {
        &self.temp_dir
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }

    fn on_ready(&mut self) {
        self.shared.ready.store(true, Ordering::Release);
        // If local text was staged before channel readiness, offer it immediately.
        if self.shared.allows_local_to_remote() && self.shared.local_text.lock().is_some() {
            let formats = vec![
                ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
            ];
            let _ = self
                .shared
                .clip_tx
                .send(ClipboardMessage::SendInitiateCopy(formats));
        }
    }

    fn on_request_format_list(&mut self) {
        if self.shared.allows_local_to_remote() && self.shared.local_text.lock().is_some() {
            let formats = vec![
                ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
                ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
            ];
            let _ = self
                .shared
                .clip_tx
                .send(ClipboardMessage::SendInitiateCopy(formats));
        }
    }

    fn on_process_negotiated_capabilities(
        &mut self,
        _capabilities: ClipboardGeneralCapabilityFlags,
    ) {
    }

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        if !self.shared.allows_remote_to_local() {
            return;
        }
        // Prefer CF_UNICODETEXT over CF_TEXT.
        let chosen = if available_formats
            .iter()
            .any(|f| f.id() == ClipboardFormatId::CF_UNICODETEXT)
        {
            Some(ClipboardFormatId::CF_UNICODETEXT)
        } else if available_formats
            .iter()
            .any(|f| f.id() == ClipboardFormatId::CF_TEXT)
        {
            Some(ClipboardFormatId::CF_TEXT)
        } else {
            None
        };

        if let Some(format_id) = chosen {
            *self.shared.pending_remote_format.lock() = Some(format_id);
            let _ = self
                .shared
                .clip_tx
                .send(ClipboardMessage::SendInitiatePaste(format_id));
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        if !self.shared.allows_local_to_remote() {
            let _ = self.shared.clip_tx.send(ClipboardMessage::SendFormatData(
                OwnedFormatDataResponse::new_error(),
            ));
            return;
        }

        let text_opt = self.shared.local_text.lock().clone();
        let response = match text_opt {
            Some(ref text) if request.format == ClipboardFormatId::CF_UNICODETEXT => {
                // Windows RDP expects CRLF line endings inside CF_UNICODETEXT.
                let crlf = normalize_to_crlf(text);
                FormatDataResponse::new_unicode_string(&crlf).into_owned()
            }
            Some(ref text) if request.format == ClipboardFormatId::CF_TEXT => {
                let crlf = normalize_to_crlf(text);
                FormatDataResponse::new_string(&crlf).into_owned()
            }
            _ => OwnedFormatDataResponse::new_error(),
        };

        let _ = self
            .shared
            .clip_tx
            .send(ClipboardMessage::SendFormatData(response));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let requested_format = self.shared.pending_remote_format.lock().take();
        if response.is_error() || !self.shared.allows_remote_to_local() {
            return;
        }
        if response.data().len() > MAX_CLIPBOARD_MESSAGE_BYTES {
            return;
        }

        let decoded = match requested_format {
            Some(ClipboardFormatId::CF_TEXT) => response.to_string().ok(),
            _ => response
                .to_unicode_string()
                .ok()
                .or_else(|| response.to_string().ok()),
        };

        let Some(text) = decoded else {
            return;
        };
        if text.is_empty() || text.len() > MAX_CLIPBOARD_TEXT_BYTES {
            return;
        }

        let digest = sha256_bytes(text.as_bytes());
        if self.shared.last_sent_hash.lock().as_ref() == Some(&digest) {
            return;
        }
        *self.shared.last_received_hash.lock() = Some(digest);
        (self.shared.on_remote_text)(text);
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _data_id: LockDataId) {}

    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

fn normalize_to_crlf(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    let mut prev_cr = false;
    for ch in input.chars() {
        if ch == '\n' && !prev_cr {
            out.push('\r');
            out.push('\n');
        } else {
            out.push(ch);
        }
        prev_cr = ch == '\r';
    }
    out
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

const fn mode_to_u8(mode: DesktopClipboardMode) -> u8 {
    match mode {
        DesktopClipboardMode::Bidirectional => 0,
        DesktopClipboardMode::LocalToRemote => 1,
        DesktopClipboardMode::RemoteToLocal => 2,
        DesktopClipboardMode::Disabled => 3,
    }
}

const fn u8_to_mode(v: u8) -> DesktopClipboardMode {
    match v {
        1 => DesktopClipboardMode::LocalToRemote,
        2 => DesktopClipboardMode::RemoteToLocal,
        3 => DesktopClipboardMode::Disabled,
        _ => DesktopClipboardMode::Bidirectional,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cliprdr_bidirectional_sync_live_toggle_and_echo_suppression() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let received = Arc::new(Mutex::new(Vec::<String>::new()));
        let recv_clone = Arc::clone(&received);
        let shared = Arc::new(RdpClipboardShared::new(
            DesktopClipboardMode::Bidirectional,
            tx,
            move |text| recv_clone.lock().push(text),
        ));
        let mut backend = PawshCliprdrBackend::new(Arc::clone(&shared));
        backend.on_ready();
        assert!(shared.is_ready());
        assert_eq!(
            backend.max_message_size(),
            Some(MAX_CLIPBOARD_MESSAGE_BYTES)
        );

        // 1. Remote offers CF_UNICODETEXT -> backend requests paste.
        backend.on_remote_copy(&[
            ClipboardFormat::new(ClipboardFormatId::CF_TEXT),
            ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT),
        ]);
        let msg = rx.try_recv().expect("expected SendInitiatePaste");
        assert!(matches!(
            msg,
            ClipboardMessage::SendInitiatePaste(ClipboardFormatId::CF_UNICODETEXT)
        ));

        // 2. Remote sends UTF-16LE response -> callback receives UTF-8 string.
        let resp = FormatDataResponse::new_unicode_string("Hello 世界");
        backend.on_format_data_response(resp);
        assert_eq!(received.lock().as_slice(), &["Hello 世界".to_string()]);

        // 3. Echo suppression: offering identical text locally does NOT trigger SendInitiateCopy.
        assert!(!shared.offer_local_text("Hello 世界".to_string()));
        assert_eq!(rx.try_recv().err(), Some(mpsc::error::TryRecvError::Empty));

        // 4. Distinct local text triggers SendInitiateCopy and answers FormatDataRequest with CRLF UTF-16LE.
        assert!(shared.offer_local_text("line1\nline2".to_string()));
        assert!(matches!(
            rx.try_recv().expect("expected SendInitiateCopy"),
            ClipboardMessage::SendInitiateCopy(_)
        ));
        backend.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        let data_msg = rx.try_recv().expect("expected SendFormatData");
        match data_msg {
            ClipboardMessage::SendFormatData(resp) => {
                assert!(!resp.is_error());
                assert_eq!(resp.to_unicode_string().unwrap(), "line1\r\nline2");
            }
            other => panic!("unexpected clipboard message: {other:?}"),
        }

        // 5. Live toggle to Disabled suppresses both remote copies and format data requests.
        shared.set_mode(DesktopClipboardMode::Disabled);
        backend.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]);
        assert_eq!(rx.try_recv().err(), Some(mpsc::error::TryRecvError::Empty));

        backend.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        let err_msg = rx
            .try_recv()
            .expect("expected error response when disabled");
        assert!(matches!(
            err_msg,
            ClipboardMessage::SendFormatData(ref r) if r.is_error()
        ));
    }
}
