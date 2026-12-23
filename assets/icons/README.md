# Pawsh Application Icons

Cross-platform application icon assets featuring Pawsh's **2.5D cartoon tilted peeking cat head + upper-right terminal prompt (`>_`)** identity with native **macOS Light & Dark** adaptive icon support.

## Directory Structure

| Path | Platform | Description |
| :--- | :--- | :--- |
| `source/pawsh-light-full.png` / `source/pawsh-dark-full.png` | Source | Full-bleed `1024×1024` Nano Banana 3D Light & Dark master renders. |
| `pawsh-light-1024.png` / `pawsh-dark-1024.png` | All | macOS-proportioned squircle transparent PNGs (Light & Dark). |
| `pawsh-glyph.svg` | UI | Monochrome `24×24` cat-head terminal brand glyph (also embedded as `IconName::Pawsh`). |
| `macos/AppIcon.icon/` | macOS 26+ | Apple Icon Composer adaptive icon (automatic **Light**, **Dark**, and **Tinted** Liquid Glass switching). |
| `macos/Assets.car` | macOS 26+ | Pre-compiled Xcode Asset Catalog generated via `actool` (`NSAppearanceNameAqua`, `NSAppearanceNameDarkAqua`, `ISAppearanceTintable`). |
| `macos/AppIcon.icns` | macOS 11–15+ | Standard multi-size `.icns` fallback (Light) for Finder and pre-Tahoe macOS. |
| `macos/AppIcon-dark.icns` | macOS | Standalone Dark `.icns` variant. |
| `macos/Info.plist` | macOS | App bundle manifest wiring `CFBundleIconName` (`Assets.car`), `CFBundleIconFile` (`AppIcon.icns`), localizations, and TCC `NS*UsageDescription` declarations for child processes. |
| `macos/entitlements.plist` | macOS | Hardened Runtime resource-access entitlements (`camera`, `audio-input`, `apple-events`, `location`, `addressbook`, `calendars`, `photos-library`) applied when signing with Hardened Runtime / Developer ID. |
| `macos/{en,zh-Hans}.lproj/InfoPlist.strings` | macOS | Localized English & Simplified Chinese TCC permission prompt descriptions bundled into `Pawsh.app/Contents/Resources/`. |
| `windows/pawsh.ico` | Windows | Full-bleed Windows 11 multi-resolution ICO (`16, 20, 24, 30, 32, 36, 40, 48, 64, 96, 128, 256` px) automatically embedded into `pawsh.exe` by `crates/pawsh-app/build.rs`. |
| `windows/pawsh.rc` | Windows | Win32 resource script referencing `pawsh.ico`. |
| `windows/pawsh-256.png` | Windows | Full-bleed `256×256` Windows PNG preview / Store tile asset. |
| `linux/pawsh.svg` | Linux | Scalable icon for Freedesktop / GNOME / KDE. |
| `linux/hicolor/*/apps/pawsh.png` | Linux | Standard Freedesktop `hicolor` PNG sizes (`16, 24, 32, 48, 64, 128, 256, 512` px) + `scalable/apps/pawsh.svg`. |
| `linux/pawsh.desktop` | Linux | Freedesktop `.desktop` launcher (`Icon=pawsh`, `StartupWMClass=pawsh`, matching GPUI `app_id`). |

## Packaging & Regeneration

- **macOS `.app` bundle (with native Light & Dark icon switching):**
  ```bash
  ./scripts/bundle-macos.sh
  # Outputs target/bundle/Pawsh.app
  ```
- **Windows:**
  `cargo build --release -p pawsh-app --bin pawsh` automatically embeds `windows/pawsh.ico` via `crates/pawsh-app/build.rs` when built on Windows with MSVC (`rc.exe`) or MinGW (`windres`).
- **Linux:**
  ```bash
  ./scripts/install-linux-icons.sh
  ```
- **Re-package all platform icons from `assets/icons/source/`:**
  ```bash
  python3 scripts/generate-icons.py
  # Or regenerate a single platform (e.g. Windows on a Windows host):
  python3 scripts/generate-icons.py --target windows
  ```
