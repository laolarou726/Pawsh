//! Built-in lightweight remote file preview / quick-edit state and external editor launcher.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Maximum remote file size loaded into the built-in text/code/log preview & quick-edit modal (512 KiB).
pub const MAX_PREVIEW_TEXT_BYTES: usize = 512 * 1024;

/// Maximum remote image size loaded into the built-in image preview modal (8 MiB).
pub const MAX_PREVIEW_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// Classification of a remote filename for built-in preview selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewFileHint {
    Image(&'static str),
    Text(&'static str),
    Generic,
}

/// Content state held by the lightweight built-in remote file preview / quick-edit modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewContentKind {
    Loading,
    Text {
        language: String,
        original: String,
        draft: String,
        editing: bool,
        cursor: usize,
    },
    Image {
        local_dir: PathBuf,
        local_path: PathBuf,
        format_label: String,
    },
    Binary,
    Error(String),
}

/// Snapshot & mutable state for an open built-in remote file preview / quick-edit overlay modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePreviewState {
    pub remote_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub permissions: u32,
    pub mtime: Option<u64>,
    pub saving: bool,
    pub save_error: Option<String>,
    pub kind: PreviewContentKind,
}

impl RemotePreviewState {
    pub fn loading(
        remote_path: String,
        file_name: String,
        size_bytes: u64,
        permissions: u32,
        mtime: Option<u64>,
    ) -> Self {
        Self {
            remote_path,
            file_name,
            size_bytes,
            permissions,
            mtime,
            saving: false,
            save_error: None,
            kind: PreviewContentKind::Loading,
        }
    }

    /// Returns `true` if the quick-edit text buffer has unsaved modifications.
    pub fn is_dirty(&self) -> bool {
        matches!(
            &self.kind,
            PreviewContentKind::Text {
                original,
                draft,
                ..
            } if draft != original
        )
    }

    /// Returns `true` when the modal is currently in editable text quick-edit mode.
    pub fn is_editing_text(&self) -> bool {
        matches!(&self.kind, PreviewContentKind::Text { editing: true, .. })
    }

    /// Toggles read-only preview vs quick-edit mode for text files.
    pub fn toggle_editing(&mut self) -> bool {
        if let PreviewContentKind::Text {
            editing,
            draft,
            cursor,
            ..
        } = &mut self.kind
        {
            *editing = !*editing;
            if *editing {
                *cursor = (*cursor).min(draft.len());
                while *cursor > 0 && !draft.is_char_boundary(*cursor) {
                    *cursor -= 1;
                }
            }
            return *editing;
        }
        false
    }

    /// Replaces the text buffer completely (used by paste/tests or revert).
    pub fn set_text_draft(&mut self, next: String) {
        if let PreviewContentKind::Text { draft, cursor, .. } = &mut self.kind {
            *cursor = next.len();
            *draft = next;
            self.save_error = None;
        }
    }

    /// Reverts unsaved quick-edit modifications back to the fetched remote text.
    pub fn revert_changes(&mut self) {
        if let PreviewContentKind::Text {
            original,
            draft,
            cursor,
            ..
        } = &mut self.kind
        {
            draft.clone_from(original);
            *cursor = draft.len();
            self.save_error = None;
        }
    }

    /// Inserts UTF-8 text (including newlines) at the active cursor byte offset.
    pub fn insert_text(&mut self, text: &str) -> bool {
        if let PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } = &mut self.kind
            && *editing
        {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            let pos = pawsh_core::clamp_char_boundary(draft, *cursor);
            draft.insert_str(pos, &normalized);
            *cursor = pos + normalized.len();
            self.save_error = None;
            return true;
        }
        false
    }

    /// Deletes one Unicode scalar before the cursor.
    pub fn backspace(&mut self) -> bool {
        if let PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } = &mut self.kind
            && *editing
        {
            let pos = pawsh_core::clamp_char_boundary(draft, *cursor);
            if pos == 0 {
                return false;
            }
            let prev = draft[..pos]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx);
            draft.drain(prev..pos);
            *cursor = prev;
            self.save_error = None;
            return true;
        }
        false
    }

    /// Deletes one Unicode scalar after the cursor.
    pub fn delete_forward(&mut self) -> bool {
        if let PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } = &mut self.kind
            && *editing
        {
            let pos = pawsh_core::clamp_char_boundary(draft, *cursor);
            if pos >= draft.len() {
                return false;
            }
            let next = draft[pos..]
                .chars()
                .next()
                .map_or(draft.len(), |ch| pos + ch.len_utf8());
            draft.drain(pos..next);
            *cursor = pos;
            self.save_error = None;
            return true;
        }
        false
    }

    /// Moves cursor left by one character.
    pub fn move_left(&mut self) -> bool {
        if let PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } = &mut self.kind
            && *editing
        {
            let pos = pawsh_core::clamp_char_boundary(draft, *cursor);
            if pos == 0 {
                return false;
            }
            *cursor = draft[..pos]
                .char_indices()
                .next_back()
                .map_or(0, |(idx, _)| idx);
            return true;
        }
        false
    }

    /// Moves cursor right by one character.
    pub fn move_right(&mut self) -> bool {
        if let PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } = &mut self.kind
            && *editing
        {
            let pos = pawsh_core::clamp_char_boundary(draft, *cursor);
            if pos >= draft.len() {
                return false;
            }
            *cursor = draft[pos..]
                .chars()
                .next()
                .map_or(draft.len(), |ch| pos + ch.len_utf8());
            return true;
        }
        false
    }

    /// Moves cursor to the start of the buffer.
    pub fn move_home(&mut self) -> bool {
        if let PreviewContentKind::Text {
            editing, cursor, ..
        } = &mut self.kind
            && *editing
        {
            *cursor = 0;
            return true;
        }
        false
    }

    /// Moves cursor to the end of the buffer.
    pub fn move_end(&mut self) -> bool {
        if let PreviewContentKind::Text {
            draft,
            editing,
            cursor,
            ..
        } = &mut self.kind
            && *editing
        {
            *cursor = draft.len();
            return true;
        }
        false
    }

    /// Returns the draft text if this preview holds text content.
    pub fn text_draft(&self) -> Option<&str> {
        match &self.kind {
            PreviewContentKind::Text { draft, .. } => Some(draft.as_str()),
            _ => None,
        }
    }

    /// Marks the current draft as cleanly saved to the remote server.
    pub fn mark_saved(&mut self, new_size: u64) {
        self.saving = false;
        self.save_error = None;
        self.size_bytes = new_size;
        if let PreviewContentKind::Text {
            original, draft, ..
        } = &mut self.kind
        {
            original.clone_from(draft);
        }
    }

    /// Returns temporary `(local_file, local_dir)` paths owned by an image preview so callers can
    /// delete them asynchronously on Tokio without blocking the GPUI UI thread.
    pub fn temp_file_paths(&self) -> Option<(PathBuf, PathBuf)> {
        if let PreviewContentKind::Image {
            local_dir,
            local_path,
            ..
        } = &self.kind
        {
            Some((local_path.clone(), local_dir.clone()))
        } else {
            None
        }
    }

    /// Removes any temporary preview image file created for this modal.
    pub fn cleanup_temp_files(&self) {
        if let Some((local_path, local_dir)) = self.temp_file_paths() {
            if let Err(err) = std::fs::remove_file(&local_path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::debug!(path = %local_path.display(), %err, "failed to remove preview temp file");
            }
            if let Err(err) = std::fs::remove_dir(&local_dir)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::debug!(path = %local_dir.display(), %err, "failed to remove preview temp dir");
            }
        }
    }
}

/// Classifies a filename into image / language-tagged text / generic preview hint.
pub fn classify_preview_extension(file_name: &str) -> PreviewFileHint {
    let lower = file_name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "dockerfile"
            | "makefile"
            | "caddyfile"
            | "vagrantfile"
            | ".bashrc"
            | ".zshrc"
            | ".profile"
            | ".gitignore"
            | ".env"
            | "hosts"
    ) {
        return PreviewFileHint::Text("Config");
    }
    let Some(ext) = Path::new(&lower).extension().and_then(|e| e.to_str()) else {
        return PreviewFileHint::Generic;
    };
    match ext {
        "png" => PreviewFileHint::Image("PNG"),
        "jpg" | "jpeg" => PreviewFileHint::Image("JPEG"),
        "gif" => PreviewFileHint::Image("GIF"),
        "webp" => PreviewFileHint::Image("WebP"),
        "bmp" => PreviewFileHint::Image("BMP"),
        "ico" => PreviewFileHint::Image("ICO"),
        "svg" => PreviewFileHint::Image("SVG"),
        "rs" => PreviewFileHint::Text("Rust"),
        "toml" => PreviewFileHint::Text("TOML"),
        "json" | "jsonc" => PreviewFileHint::Text("JSON"),
        "yaml" | "yml" => PreviewFileHint::Text("YAML"),
        "md" | "markdown" => PreviewFileHint::Text("Markdown"),
        "sh" | "bash" | "zsh" | "fish" => PreviewFileHint::Text("Shell"),
        "py" => PreviewFileHint::Text("Python"),
        "js" | "mjs" | "cjs" => PreviewFileHint::Text("JavaScript"),
        "ts" | "tsx" => PreviewFileHint::Text("TypeScript"),
        "go" => PreviewFileHint::Text("Go"),
        "c" | "h" | "cpp" | "hpp" => PreviewFileHint::Text("C/C++"),
        "sql" => PreviewFileHint::Text("SQL"),
        "html" | "htm" | "xml" => PreviewFileHint::Text("Markup"),
        "css" | "scss" => PreviewFileHint::Text("CSS"),
        "ini" | "conf" | "cfg" | "env" | "properties" => PreviewFileHint::Text("Config"),
        "log" => PreviewFileHint::Text("Log"),
        "txt" | "csv" | "tsv" => PreviewFileHint::Text("Text"),
        _ => PreviewFileHint::Generic,
    }
}

/// Returns `true` if `bytes` looks like binary data (contains NUL bytes in the first 8 KiB).
pub fn is_probably_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

/// Safely splits a configured external editor command string into `(program, args)` supporting
/// quoted paths and flags without invoking a shell interpreter.
pub fn parse_editor_command(raw: &str) -> Option<(String, Vec<String>)> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.trim().chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            Some(q) => {
                if ch == '\\' && chars.peek() == Some(&q) {
                    if let Some(escaped_quote) = chars.next() {
                        current.push(escaped_quote);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                }
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        parts.push(std::mem::take(&mut current));
                    }
                }
                other => current.push(other),
            },
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    if parts.is_empty() {
        return None;
    }
    let program = parts.remove(0);
    Some((program, parts))
}

/// Launches either the user-configured external editor or the platform default handler for
/// `local_path` via direct `std::process::Command` argument passing (never shell-interpolating).
pub fn launch_external_editor(
    configured_editor: Option<&str>,
    local_path: &Path,
) -> Result<(), String> {
    if let Some(raw) = configured_editor.filter(|s| !s.trim().is_empty()) {
        let (program, args) = parse_editor_command(raw)
            .ok_or_else(|| "Invalid external editor command".to_string())?;
        Command::new(&program)
            .args(&args)
            .arg(local_path)
            .spawn()
            .map_err(|err| format!("Failed to launch '{program}': {err}"))?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(local_path)
            .spawn()
            .map_err(|err| format!("Failed to open file with macOS default editor: {err}"))?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32.exe")
            .arg("url.dll,FileProtocolHandler")
            .arg(local_path)
            .spawn()
            .map_err(|err| format!("Failed to open file with Windows default handler: {err}"))?;
        Ok(())
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Command::new("xdg-open")
            .arg(local_path)
            .spawn()
            .map_err(|err| format!("Failed to open file with xdg-open: {err}"))?;
        Ok(())
    }
}
