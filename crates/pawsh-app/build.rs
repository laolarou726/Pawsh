//! Platform build script for `pawsh-app`.
//!
//! On Windows targets, compiles `assets/icons/windows/pawsh.rc` (`pawsh.ico`) into a Win32
//! resource object and links it directly into `pawsh.exe` so Explorer, the taskbar, Alt+Tab,
//! and window chrome display the Pawsh icon automatically with zero external crate dependencies.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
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

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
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
        .map(|o| o.status.success() || !o.stdout.is_empty() || !o.stderr.is_empty())
        .unwrap_or(false)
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
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits_bin)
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
