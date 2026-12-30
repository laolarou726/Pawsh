//! Reusable native OS file/folder picker dialogs and localized [`PathInputRow`] builders.
//!
//! Centralizes GPUI's asynchronous `cx.prompt_for_paths` and `cx.prompt_for_new_path` plumbing:
//! - Never blocks the UI thread.
//! - Gracefully ignores dialog cancellation (leaving the existing text value intact).
//! - Re-activates the originating window after the OS modal closes.
//! - Guarantees Windows safety by never setting `files: true` and `directories: true` in the same
//!   [`PathPromptOptions`] (on Windows, `FOS_PICKFOLDERS` makes the dialog folder-only).

use crate::i18n::I18nUiExt;
use crate::icons::IconName;
use gpui_kit::{App, IntoElement, PathPromptOptions, SharedString, Window};
use pawsh_components::{ComponentTheme, PathInputRow, PathPickerMode};
use pawsh_core::{CoreKey, I18nSnapshot};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Platform-safe native open-dialog target kind (never sets both `files` and `directories` at once).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NativePathPickerKind {
    /// Pick a single existing file (`files: true, directories: false, multiple: false`).
    File,
    /// Pick one or more existing files (`files: true, directories: false, multiple: true`).
    MultipleFiles,
    /// Pick a single existing directory (`files: false, directories: true, multiple: false`).
    Directory,
}

impl NativePathPickerKind {
    /// Converts this picker kind into GPUI [`PathPromptOptions`].
    #[must_use]
    pub fn to_prompt_options(self, prompt: Option<SharedString>) -> PathPromptOptions {
        match self {
            Self::File => PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt,
            },
            Self::MultipleFiles => PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt,
            },
            Self::Directory => PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt,
            },
        }
    }
}

/// Formats a picked [`Path`] into a clean display string suitable for a single-line path input.
#[must_use]
pub fn format_picked_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Formats one or more picked [`PathBuf`]s into a comma-separated string (matching OpenSSH
/// `CertificateFile` multi-file input conventions).
#[must_use]
pub fn format_picked_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| format_picked_path(p))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Opens a native OS file or folder picker asynchronously on the platform dialog thread.
///
/// - Invokes `on_picked` on the foreground UI thread only when the user confirms a non-empty
///   selection; dialog cancellation leaves caller state untouched.
/// - Re-activates `window` after the dialog closes so keyboard focus returns cleanly.
pub fn open_native_path_picker(
    kind: NativePathPickerKind,
    prompt: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
    on_picked: impl FnOnce(Vec<PathBuf>, &mut Window, &mut App) + 'static,
) {
    let rx = cx.prompt_for_paths(kind.to_prompt_options(prompt));
    let win_handle = window.window_handle();
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = rx.await
            && !paths.is_empty()
        {
            let _ = win_handle.update(cx, |_, window, cx| {
                on_picked(paths, window, cx);
                window.activate_window();
            });
        }
    })
    .detach();
}

/// Convenience wrapper around [`open_native_path_picker`] yielding the first chosen [`PathBuf`].
pub fn open_native_single_path_picker(
    kind: NativePathPickerKind,
    prompt: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
    on_picked: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static,
) {
    open_native_path_picker(kind, prompt, window, cx, move |paths, window, cx| {
        if let Some(first) = paths.into_iter().next() {
            on_picked(first, window, cx);
        }
    });
}

/// Opens a native OS Save-File path dialog asynchronously (`cx.prompt_for_new_path`).
///
/// Cancelling the dialog is a graceful no-op; confirming invokes `on_picked` and re-activates
/// the originating window.
pub fn open_native_save_path_picker(
    initial_dir: &Path,
    suggested_name: Option<&str>,
    window: &mut Window,
    cx: &mut App,
    on_picked: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static,
) {
    let rx = cx.prompt_for_new_path(initial_dir, suggested_name);
    let win_handle = window.window_handle();
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = rx.await {
            let _ = win_handle.update(cx, |_, window, cx| {
                on_picked(path, window, cx);
                window.activate_window();
            });
        }
    })
    .detach();
}

/// Builds a localized [`PathInputRow`] pre-wired with Pawsh's standard icons and tooltips.
#[must_use]
pub fn localized_path_input_row(
    id_prefix: impl Into<SharedString>,
    input: impl IntoElement,
    mode: PathPickerMode,
    i18n: &I18nSnapshot,
    ct: &ComponentTheme,
) -> PathInputRow {
    match mode {
        PathPickerMode::File => PathInputRow::new(
            id_prefix,
            input,
            mode,
            IconName::FolderOpen,
            i18n.msg_shared(CoreKey::CommonBrowse),
            ct,
        )
        .browse_tooltip(i18n.msg_shared(CoreKey::CommonSelectFile)),
        PathPickerMode::MultipleFiles => PathInputRow::new(
            id_prefix,
            input,
            mode,
            IconName::FolderOpen,
            i18n.msg_shared(CoreKey::CommonBrowse),
            ct,
        )
        .browse_tooltip(i18n.msg_shared(CoreKey::CommonSelectFiles)),
        PathPickerMode::Directory => PathInputRow::new(
            id_prefix,
            input,
            mode,
            IconName::FolderOpen,
            i18n.msg_shared(CoreKey::CommonBrowse),
            ct,
        )
        .browse_tooltip(i18n.msg_shared(CoreKey::CommonSelectFolder)),
        PathPickerMode::FileOrDirectory => PathInputRow::new(
            id_prefix,
            input,
            mode,
            IconName::FolderOpen,
            i18n.msg_shared(CoreKey::CommonBrowseFile),
            ct,
        )
        .file_icon(IconName::File)
        .browse_tooltip(i18n.msg_shared(CoreKey::CommonSelectFile))
        .folder_label(i18n.msg_shared(CoreKey::CommonBrowseFolder))
        .folder_tooltip(i18n.msg_shared(CoreKey::CommonSelectFolder)),
        PathPickerMode::SaveFile => PathInputRow::new(
            id_prefix,
            input,
            mode,
            IconName::FolderOpen,
            i18n.msg_shared(CoreKey::CommonBrowse),
            ct,
        )
        .browse_tooltip(i18n.msg_shared(CoreKey::CommonChooseSaveLocation)),
    }
}

/// Builds a localized single-file [`PathInputRow`] wired directly to the native OS file picker.
#[must_use]
pub fn browse_file_input_row(
    id_prefix: impl Into<SharedString>,
    input: impl IntoElement,
    prompt: Option<SharedString>,
    i18n: &I18nSnapshot,
    ct: &ComponentTheme,
    on_picked: impl Fn(String, &mut Window, &mut App) + 'static,
) -> PathInputRow {
    let prompt = prompt.unwrap_or_else(|| i18n.msg_shared(CoreKey::CommonSelectFile));
    let cb = Rc::new(on_picked);
    localized_path_input_row(id_prefix, input, PathPickerMode::File, i18n, ct).on_browse(
        move |window, cx| {
            let cb_done = Rc::clone(&cb);
            open_native_single_path_picker(
                NativePathPickerKind::File,
                Some(prompt.clone()),
                window,
                cx,
                move |path, window, cx| {
                    cb_done(format_picked_path(&path), window, cx);
                },
            );
        },
    )
}

/// Builds a localized multi-file [`PathInputRow`] wired directly to the native OS file picker.
///
/// Selected paths are formatted with [`format_picked_paths`] (comma-space separated).
#[must_use]
pub fn browse_multiple_files_input_row(
    id_prefix: impl Into<SharedString>,
    input: impl IntoElement,
    prompt: Option<SharedString>,
    i18n: &I18nSnapshot,
    ct: &ComponentTheme,
    on_picked: impl Fn(String, &mut Window, &mut App) + 'static,
) -> PathInputRow {
    let prompt = prompt.unwrap_or_else(|| i18n.msg_shared(CoreKey::CommonSelectFiles));
    let cb = Rc::new(on_picked);
    localized_path_input_row(id_prefix, input, PathPickerMode::MultipleFiles, i18n, ct).on_browse(
        move |window, cx| {
            let cb_done = Rc::clone(&cb);
            open_native_path_picker(
                NativePathPickerKind::MultipleFiles,
                Some(prompt.clone()),
                window,
                cx,
                move |paths, window, cx| {
                    cb_done(format_picked_paths(&paths), window, cx);
                },
            );
        },
    )
}

/// Builds a localized directory [`PathInputRow`] wired directly to the native OS folder picker.
#[must_use]
pub fn browse_dir_input_row(
    id_prefix: impl Into<SharedString>,
    input: impl IntoElement,
    prompt: Option<SharedString>,
    i18n: &I18nSnapshot,
    ct: &ComponentTheme,
    on_picked: impl Fn(String, &mut Window, &mut App) + 'static,
) -> PathInputRow {
    let prompt = prompt.unwrap_or_else(|| i18n.msg_shared(CoreKey::CommonSelectFolder));
    let cb = Rc::new(on_picked);
    localized_path_input_row(id_prefix, input, PathPickerMode::Directory, i18n, ct).on_browse(
        move |window, cx| {
            let cb_done = Rc::clone(&cb);
            open_native_single_path_picker(
                NativePathPickerKind::Directory,
                Some(prompt.clone()),
                window,
                cx,
                move |path, window, cx| {
                    cb_done(format_picked_path(&path), window, cx);
                },
            );
        },
    )
}

/// Builds a localized dual File + Folder [`PathInputRow`] wired directly to separate native OS
/// file and folder pickers so both files and directories can be chosen on every platform.
#[must_use]
pub fn browse_file_or_dir_input_row(
    id_prefix: impl Into<SharedString>,
    input: impl IntoElement,
    file_prompt: Option<SharedString>,
    dir_prompt: Option<SharedString>,
    i18n: &I18nSnapshot,
    ct: &ComponentTheme,
    on_picked: impl Fn(String, &mut Window, &mut App) + 'static,
) -> PathInputRow {
    let file_prompt = file_prompt.unwrap_or_else(|| i18n.msg_shared(CoreKey::CommonSelectFile));
    let dir_prompt = dir_prompt.unwrap_or_else(|| i18n.msg_shared(CoreKey::CommonSelectFolder));
    let cb_file = Rc::new(on_picked);
    let cb_dir = Rc::clone(&cb_file);
    localized_path_input_row(id_prefix, input, PathPickerMode::FileOrDirectory, i18n, ct)
        .on_browse(move |window, cx| {
            let cb_done = Rc::clone(&cb_file);
            open_native_single_path_picker(
                NativePathPickerKind::File,
                Some(file_prompt.clone()),
                window,
                cx,
                move |path, window, cx| {
                    cb_done(format_picked_path(&path), window, cx);
                },
            );
        })
        .on_browse_folder(move |window, cx| {
            let cb_done = Rc::clone(&cb_dir);
            open_native_single_path_picker(
                NativePathPickerKind::Directory,
                Some(dir_prompt.clone()),
                window,
                cx,
                move |path, window, cx| {
                    cb_done(format_picked_path(&path), window, cx);
                },
            );
        })
}

/// Builds a localized save-location [`PathInputRow`] wired directly to the native OS Save dialog.
#[must_use]
pub fn browse_save_file_input_row(
    id_prefix: impl Into<SharedString>,
    input: impl IntoElement,
    initial_dir: PathBuf,
    suggested_name: Option<String>,
    i18n: &I18nSnapshot,
    ct: &ComponentTheme,
    on_picked: impl Fn(String, &mut Window, &mut App) + 'static,
) -> PathInputRow {
    let cb = Rc::new(on_picked);
    localized_path_input_row(id_prefix, input, PathPickerMode::SaveFile, i18n, ct).on_browse(
        move |window, cx| {
            let cb_done = Rc::clone(&cb);
            open_native_save_path_picker(
                &initial_dir,
                suggested_name.as_deref(),
                window,
                cx,
                move |path, window, cx| {
                    cb_done(format_picked_path(&path), window, cx);
                },
            );
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_options_never_mix_files_and_directories() {
        let file = NativePathPickerKind::File.to_prompt_options(Some("Pick".into()));
        assert!(file.files);
        assert!(!file.directories);
        assert!(!file.multiple);
        assert_eq!(file.prompt.as_deref(), Some("Pick"));

        let multi = NativePathPickerKind::MultipleFiles.to_prompt_options(None);
        assert!(multi.files);
        assert!(!multi.directories);
        assert!(multi.multiple);

        let dir = NativePathPickerKind::Directory.to_prompt_options(Some("Folder".into()));
        assert!(!dir.files);
        assert!(dir.directories);
        assert!(!dir.multiple);
        assert_eq!(dir.prompt.as_deref(), Some("Folder"));
    }

    #[test]
    fn format_picked_paths_joins_with_comma_space() {
        assert_eq!(format_picked_paths(&[]), "");
        assert_eq!(
            format_picked_paths(&[PathBuf::from("/tmp/a.pub")]),
            "/tmp/a.pub"
        );
        assert_eq!(
            format_picked_paths(&[
                PathBuf::from("/tmp/a-cert.pub"),
                PathBuf::from("/tmp/b-cert.pub"),
            ]),
            "/tmp/a-cert.pub, /tmp/b-cert.pub"
        );
    }
}
