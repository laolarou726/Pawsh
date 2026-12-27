//! Semantic file-type icon mapper for the SFTP local and remote file browsers.
//!
//! Maps entry kinds (directories, symlinks), file extensions, well-known filenames, hidden
//! configuration files, and Unix execute permission bits to crisp embedded [`IconName`] vectors.

use pawsh_ssh::{SftpDirEntry, SftpFileKind};
use pawsh_ui::IconName;

/// High-level semantic category paired with each resolved [`IconName`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileIconCategory {
    Directory,
    Symlink,
    Archive,
    Code,
    StructuredData,
    Config,
    Image,
    Media,
    Document,
    Script,
    Security,
    Generic,
}

/// Classifies an entry into its semantic [`IconName`] and [`FileIconCategory`].
pub fn classify_file_icon(
    kind: SftpFileKind,
    name: &str,
    permissions: u32,
) -> (IconName, FileIconCategory) {
    match kind {
        SftpFileKind::Directory => return (IconName::Folder, FileIconCategory::Directory),
        SftpFileKind::Symlink => return (IconName::FileSymlink, FileIconCategory::Symlink),
        SftpFileKind::File | SftpFileKind::Other => {}
    }

    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();

    // 1. Compound archive extensions (`.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`, `.tar.lz4`).
    if lower.ends_with(".tar.gz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tar.lz4")
    {
        return (IconName::Package, FileIconCategory::Archive);
    }

    // 2. Well-known exact filenames (case-insensitive).
    match lower.as_str() {
        "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | "authorized_keys" | "known_hosts"
        | "known_hosts.old" => {
            return (IconName::Key, FileIconCategory::Security);
        }
        "dockerfile" | "containerfile" | "makefile" | "gnumakefile" | "justfile" | "rakefile"
        | "gemfile" | "vagrantfile" | "cmakelists.txt" | "build" | "workspace" => {
            return (IconName::FileCode, FileIconCategory::Code);
        }
        "cargo.lock" | "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" | "poetry.lock" => {
            return (IconName::Code, FileIconCategory::StructuredData);
        }
        "readme" | "license" | "copying" | "changelog" | "notice" | "authors" => {
            return (IconName::FileText, FileIconCategory::Document);
        }
        _ => {}
    }

    // 3. Extension-based classification (ignoring leading dot for dotfiles like `.bashrc`).
    if let Some(dot_idx) = lower.rfind('.')
        && dot_idx > 0
        && dot_idx + 1 < lower.len()
    {
        let ext = &lower[dot_idx + 1..];
        if let Some(mapped) = classify_extension(ext) {
            return mapped;
        }
    }

    // 4. Hidden/dotfiles without a recognized code/image/doc extension (e.g. `.bashrc`, `.env`).
    if lower.starts_with('.') {
        return (IconName::Sliders, FileIconCategory::Config);
    }

    // 5. Executable Unix binaries / scripts without an extension.
    if (permissions & 0o111) != 0 {
        return (IconName::Terminal, FileIconCategory::Script);
    }

    (IconName::File, FileIconCategory::Generic)
}

fn classify_extension(ext: &str) -> Option<(IconName, FileIconCategory)> {
    match ext {
        // Archives & packages
        "tar" | "gz" | "tgz" | "bz2" | "tbz2" | "xz" | "txz" | "zst" | "tzst" | "lz4" | "zip"
        | "7z" | "rar" | "jar" | "war" | "ear" | "deb" | "rpm" | "dmg" | "iso" | "pkg" | "cab"
        | "whl" | "apk" => Some((IconName::Package, FileIconCategory::Archive)),

        // Keys & certificates
        "pem" | "key" | "pub" | "crt" | "cer" | "der" | "p12" | "pfx" | "jks" | "asc" | "gpg" => {
            Some((IconName::Key, FileIconCategory::Security))
        }

        // Source code
        "rs" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" | "py" | "pyi"
        | "go" | "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "java" | "kt" | "kts"
        | "swift" | "rb" | "php" | "cs" | "fs" | "zig" | "lua" | "sql" | "html" | "htm" | "css"
        | "scss" | "sass" | "less" | "vue" | "svelte" | "dart" | "ex" | "exs" | "erl" | "hs"
        | "ml" | "scala" | "r" | "jl" | "proto" | "graphql" | "gql" | "wasm" | "asm" | "s"
        | "vim" | "el" | "clj" | "groovy" => Some((IconName::FileCode, FileIconCategory::Code)),

        // Structured data (JSON / TOML / YAML / XML / IaC)
        "json" | "jsonc" | "json5" | "jsonl" | "ndjson" | "toml" | "yaml" | "yml" | "xml"
        | "plist" | "hcl" | "tf" | "tfvars" | "nix" => {
            Some((IconName::Code, FileIconCategory::StructuredData))
        }

        // Configuration files
        "ini" | "cfg" | "conf" | "config" | "env" | "properties" | "service" | "socket"
        | "timer" | "rules" | "rc" => Some((IconName::Sliders, FileIconCategory::Config)),

        // Images
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff"
        | "avif" | "heic" | "heif" | "psd" | "raw" => {
            Some((IconName::Image, FileIconCategory::Image))
        }

        // Audio & video media
        "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "mp4" | "mkv"
        | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" => {
            Some((IconName::Play, FileIconCategory::Media))
        }

        // PDF, documents, prose, spreadsheets, logs
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "ppt" | "pptx" | "md"
        | "markdown" | "mdx" | "txt" | "rst" | "org" | "adoc" | "csv" | "tsv" | "log" | "out" => {
            Some((IconName::FileText, FileIconCategory::Document))
        }

        // Shell scripts & runnable binaries
        "sh" | "bash" | "zsh" | "fish" | "ksh" | "csh" | "ps1" | "psm1" | "bat" | "cmd" | "exe"
        | "appimage" | "run" | "bin" | "command" => {
            Some((IconName::Terminal, FileIconCategory::Script))
        }

        _ => None,
    }
}

/// Resolves the semantic [`IconName`] for a remote [`SftpDirEntry`].
pub fn icon_for_remote_entry(entry: &SftpDirEntry) -> IconName {
    classify_file_icon(entry.metadata.kind, &entry.name, entry.metadata.permissions).0
}

/// Resolves the semantic [`IconName`] for a local file or directory entry.
pub fn icon_for_local_entry(is_dir: bool, name: &str) -> IconName {
    let kind = if is_dir {
        SftpFileKind::Directory
    } else {
        SftpFileKind::File
    };
    classify_file_icon(kind, name, 0).0
}

/// Resolves the semantic [`IconName`] from a relative or full path string.
pub fn icon_for_path(is_dir: bool, path: &str) -> IconName {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    icon_for_local_entry(is_dir, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_semantic_file_types_and_permissions_accurately() {
        assert_eq!(
            classify_file_icon(SftpFileKind::Directory, "src", 0o755),
            (IconName::Folder, FileIconCategory::Directory)
        );
        assert_eq!(
            classify_file_icon(SftpFileKind::Symlink, "current", 0o777),
            (IconName::FileSymlink, FileIconCategory::Symlink)
        );
        // Archives
        for name in [
            "backup.tar.gz",
            "release.tgz",
            "bundle.zip",
            "pkg.7z",
            "app.deb",
        ] {
            assert_eq!(
                classify_file_icon(SftpFileKind::File, name, 0o644),
                (IconName::Package, FileIconCategory::Archive),
                "archive {name}"
            );
        }
        // Code
        for name in [
            "main.rs",
            "index.ts",
            "app.jsx",
            "server.py",
            "cmd.go",
            "Dockerfile",
            "Makefile",
        ] {
            assert_eq!(
                classify_file_icon(SftpFileKind::File, name, 0o644),
                (IconName::FileCode, FileIconCategory::Code),
                "code {name}"
            );
        }
        // Structured data
        for name in ["Cargo.toml", "package.json", "deploy.yaml", "values.yml"] {
            assert_eq!(
                classify_file_icon(SftpFileKind::File, name, 0o644),
                (IconName::Code, FileIconCategory::StructuredData),
                "data {name}"
            );
        }
        // Config & dotfiles
        for name in [".bashrc", ".gitignore", ".env", "nginx.conf", "php.ini"] {
            assert_eq!(
                classify_file_icon(SftpFileKind::File, name, 0o644),
                (IconName::Sliders, FileIconCategory::Config),
                "config {name}"
            );
        }
        // Images & media
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "logo.png", 0o644),
            (IconName::Image, FileIconCategory::Image)
        );
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "demo.mp4", 0o644),
            (IconName::Play, FileIconCategory::Media)
        );
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "track.mp3", 0o644),
            (IconName::Play, FileIconCategory::Media)
        );
        // Docs & PDF
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "manual.pdf", 0o644),
            (IconName::FileText, FileIconCategory::Document)
        );
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "README.md", 0o644),
            (IconName::FileText, FileIconCategory::Document)
        );
        // Scripts & executables
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "deploy.sh", 0o755),
            (IconName::Terminal, FileIconCategory::Script)
        );
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "pawsh-cli", 0o755),
            (IconName::Terminal, FileIconCategory::Script)
        );
        // Keys
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "id_ed25519", 0o600),
            (IconName::Key, FileIconCategory::Security)
        );
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "server.pem", 0o600),
            (IconName::Key, FileIconCategory::Security)
        );
        // Generic fallback
        assert_eq!(
            classify_file_icon(SftpFileKind::File, "data.unknownext", 0o644),
            (IconName::File, FileIconCategory::Generic)
        );
    }
}
