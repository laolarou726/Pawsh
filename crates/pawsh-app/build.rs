//! Platform build script for `pawsh-app`.
//!
//! 1. Generates `$OUT_DIR/embedded_release_notes.rs` on ALL platforms so the About tab displays
//!    formatted bilingual ("What's New") release notes even offline or on Linux builds where the
//!    auto-updater is disabled.
//! 2. On Windows targets, compiles `assets/icons/windows/pawsh.rc` (`pawsh.ico`) into a Win32
//!    resource object and links it directly into `pawsh.exe` so Explorer, the taskbar, Alt+Tab,
//!    and window chrome display the Pawsh icon automatically with zero external crate dependencies.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    generate_embedded_release_notes();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"));
    let win_icon_dir = manifest_dir
        .join("..")
        .join("..")
        .join("assets")
        .join("icons")
        .join("windows");
    let rc_file = win_icon_dir.join("pawsh.rc");
    let ico_file = win_icon_dir.join("pawsh.ico");

    println!("cargo:rerun-if-changed={}", rc_file.display());
    println!("cargo:rerun-if-changed={}", ico_file.display());

    if !rc_file.exists() || !ico_file.exists() {
        println!(
            "cargo:warning=Windows icon assets missing at {}; skipping icon embedding",
            win_icon_dir.display()
        );
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "msvc" {
        let res_file = out_dir.join("pawsh.res");
        if let Some(rc_bin) = find_rc_exe() {
            let status = Command::new(&rc_bin)
                .args(["/nologo", "/fo"])
                .arg(&res_file)
                .arg(&rc_file)
                .status();
            if matches!(status, Ok(s) if s.success()) {
                println!("cargo:rustc-link-arg-bins={}", res_file.display());
                return;
            }
            println!(
                "cargo:warning=rc.exe ({}) failed to compile {}; skipping Windows icon embedding",
                rc_bin.display(),
                rc_file.display()
            );
        } else {
            println!(
                "cargo:warning=Windows SDK rc.exe not found on PATH; build from a Visual Studio Developer Prompt to embed pawsh.ico"
            );
        }
    } else {
        let obj_file = out_dir.join("pawsh_res.o");
        for tool in ["windres", "x86_64-w64-mingw32-windres", "llvm-windres"] {
            let status = Command::new(tool)
                .arg(&rc_file)
                .args(["-O", "coff", "-o"])
                .arg(&obj_file)
                .status();
            if matches!(status, Ok(s) if s.success()) {
                println!("cargo:rustc-link-arg-bins={}", obj_file.display());
                return;
            }
        }
        println!(
            "cargo:warning=windres/llvm-windres not found; skipping Windows icon embedding for non-MSVC target"
        );
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok_and(|o| o.status.success() || !o.stdout.is_empty() || !o.stderr.is_empty())
    {
        return Some(PathBuf::from("rc.exe"));
    }

    // Fallback: locate latest Windows 10/11 SDK rc.exe under Program Files (x86)\Windows Kits\10\bin
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    let mut versions: Vec<PathBuf> = fs::read_dir(kits_bin)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    versions.reverse();
    for ver in versions {
        let candidate = ver.join(arch).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn generate_embedded_release_notes() {
    println!("cargo:rerun-if-env-changed=PAWSH_RELEASE_NOTES_EN_FILE");
    println!("cargo:rerun-if-env-changed=PAWSH_RELEASE_NOTES_ZH_FILE");
    println!("cargo:rerun-if-env-changed=PAWSH_RELEASE_DATE_FILE");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"));
    let repo_root = manifest_dir.join("..").join("..");
    let changelog_en_path = repo_root.join("CHANGELOG.md");
    let changelog_zh_path = repo_root.join("CHANGELOG_CN.md");
    println!("cargo:rerun-if-changed={}", changelog_en_path.display());
    println!("cargo:rerun-if-changed={}", changelog_zh_path.display());

    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_default();

    let env_en = read_env_file("PAWSH_RELEASE_NOTES_EN_FILE");
    let env_zh = read_env_file("PAWSH_RELEASE_NOTES_ZH_FILE");
    let env_date = read_env_file("PAWSH_RELEASE_DATE_FILE");

    let (date, notes_en, notes_zh) = if let Some(en) = env_en {
        let zh = env_zh.unwrap_or_else(|| en.clone());
        let date = env_date.unwrap_or_default();
        (
            date.trim().to_string(),
            en.trim().to_string(),
            zh.trim().to_string(),
        )
    } else {
        let en_doc = fs::read_to_string(&changelog_en_path).unwrap_or_default();
        let zh_doc = fs::read_to_string(&changelog_zh_path).unwrap_or_default();
        let en_sec = extract_changelog_section(&en_doc, &pkg_version);
        let zh_sec = extract_changelog_section(&zh_doc, &pkg_version);

        let date = en_sec
            .as_ref()
            .map(|(d, _)| d.as_str())
            .filter(|d| !d.is_empty())
            .or_else(|| {
                zh_sec
                    .as_ref()
                    .map(|(d, _)| d.as_str())
                    .filter(|d| !d.is_empty())
            })
            .unwrap_or("")
            .to_string();
        let en_body = en_sec.map_or_default(|(_, b)| b);
        let zh_body = zh_sec
            .map(|(_, b)| b)
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| en_body.clone());
        (date, en_body, zh_body)
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    let dest = out_dir.join("embedded_release_notes.rs");
    let generated = format!(
        "// Auto-generated by build.rs; do not edit manually.\n\
         pub const CURRENT_RELEASE_VERSION: &str = {pkg_version:?};\n\
         pub const CURRENT_RELEASE_DATE: &str = {date:?};\n\
         pub const CURRENT_RELEASE_NOTES_EN: &str = {notes_en:?};\n\
         pub const CURRENT_RELEASE_NOTES_ZH_CN: &str = {notes_zh:?};\n"
    );
    fs::write(&dest, generated).expect("failed to write embedded_release_notes.rs");
}

fn read_env_file(var_name: &str) -> Option<String> {
    let raw = env::var(var_name).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    println!("cargo:rerun-if-changed={}", path.display());
    fs::read_to_string(path)
        .ok()
        .filter(|s| !s.trim().is_empty())
}

fn extract_changelog_section(text: &str, target_version: &str) -> Option<(String, String)> {
    let normalized = text.replace("\r\n", "\n");
    let trimmed_target = target_version.trim();
    let target = trimmed_target
        .strip_prefix('v')
        .or_else(|| trimmed_target.strip_prefix('V'))
        .unwrap_or(trimmed_target);

    let mut current_ver: Option<String> = None;
    let mut current_date = String::new();
    let mut buf: Vec<&str> = Vec::new();
    let mut first_release: Option<(String, String)> = None;

    let flush = |ver: Option<String>,
                 date: String,
                 lines: &mut Vec<&str>,
                 first: &mut Option<(String, String)>|
     -> Option<(String, String)> {
        let ver = ver?;
        let body = trim_changelog_body(lines);
        lines.clear();
        if body.is_empty() {
            return None;
        }
        if ver == target {
            return Some((date, body));
        }
        if first.is_none() {
            *first = Some((date, body));
        }
        None
    };

    for line in normalized.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("## ") {
            if let Some(exact) = flush(
                current_ver.take(),
                std::mem::take(&mut current_date),
                &mut buf,
                &mut first_release,
            ) {
                return Some(exact);
            }
            if let Some((ver, date)) = parse_changelog_heading(rest.trim())
                && !ver.eq_ignore_ascii_case("unreleased")
            {
                current_ver = Some(ver);
                current_date = date;
            }
            continue;
        }
        if current_ver.is_some() {
            buf.push(line);
        }
    }

    if let Some(exact) = flush(
        current_ver.take(),
        current_date,
        &mut buf,
        &mut first_release,
    ) {
        return Some(exact);
    }
    first_release
}

fn parse_changelog_heading(rest: &str) -> Option<(String, String)> {
    let mut parts = rest.splitn(2, |c: char| c.is_whitespace());
    let raw_token = parts.next()?.trim();
    if raw_token.is_empty() {
        return None;
    }
    let inner = raw_token
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw_token);
    let ver = inner
        .strip_prefix('v')
        .or_else(|| inner.strip_prefix('V'))
        .unwrap_or(inner);
    if ver.is_empty() {
        return None;
    }
    let date = parts
        .next()
        .map(str::trim)
        .and_then(|tail| {
            tail.strip_prefix('-')
                .or_else(|| tail.strip_prefix('–'))
                .or_else(|| tail.strip_prefix('—'))
                .map(str::trim)
        })
        .unwrap_or("")
        .to_string();
    Some((ver.to_string(), date))
}

fn trim_changelog_body(lines: &[&str]) -> String {
    let mut end = lines.len();
    while end > 0 {
        let trimmed = lines[end - 1].trim();
        if trimmed.is_empty() || is_link_reference_def(trimmed) {
            end -= 1;
        } else {
            break;
        }
    }
    let mut start = 0;
    while start < end && lines[start].trim().is_empty() {
        start += 1;
    }
    lines[start..end].join("\n").trim().to_string()
}

fn is_link_reference_def(trimmed: &str) -> bool {
    let Some(after_open) = trimmed.strip_prefix('[') else {
        return false;
    };
    let Some(close_idx) = after_open.find("]: ") else {
        return false;
    };
    let url = after_open[close_idx + 3..].trim();
    !url.is_empty() && !url.contains(' ')
}
