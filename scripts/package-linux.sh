#!/usr/bin/env bash
set -euo pipefail

# Package a compiled Linux Pawsh binary into tar.gz, .deb, .rpm, and .AppImage artifacts.
#
# Usage:
#   ./scripts/package-linux.sh \
#     --target x86_64-unknown-linux-gnu \
#     --arch x86_64 \
#     --version 0.1.0 \
#     --out dist \
#     [--appimagetool /usr/local/bin/appimagetool]

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET=""
ARCH=""
VERSION=""
OUT_DIR="dist"
APPIMAGETOOL="appimagetool"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)
      TARGET="${2:-}"
      shift 2
      ;;
    --arch)
      ARCH="${2:-}"
      shift 2
      ;;
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --out)
      OUT_DIR="${2:-}"
      shift 2
      ;;
    --appimagetool)
      APPIMAGETOOL="${2:-}"
      shift 2
      ;;
    -h|--help)
      sed -n '4,11p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

[[ -n "$TARGET" && -n "$ARCH" && -n "$VERSION" ]] || {
  echo "Usage: $0 --target <triple> --arch <x86_64|arm64> --version <ver> [--out <dir>] [--appimagetool <path>]" >&2
  exit 1
}

case "$ARCH" in
  x86_64)
    ELF_EXPECT="x86-64"
    NFPM_ARCH="amd64"
    APPIMAGE_ARCH="x86_64"
    ;;
  arm64)
    ELF_EXPECT="ARM aarch64"
    NFPM_ARCH="arm64"
    APPIMAGE_ARCH="aarch64"
    ;;
  *)
    echo "Unsupported --arch value: $ARCH (expected x86_64 or arm64)" >&2
    exit 1
    ;;
esac

BIN_PATH="$REPO_ROOT/target/$TARGET/release/pawsh"
if [[ ! -x "$BIN_PATH" ]]; then
  echo "Binary not found or not executable at $BIN_PATH" >&2
  exit 1
fi

# Verify ELF architecture
if command -v file >/dev/null 2>&1; then
  FILE_INFO="$(file "$BIN_PATH")"
  echo "ELF info: $FILE_INFO"
  if [[ "$FILE_INFO" != *"$ELF_EXPECT"* ]]; then
    echo "Architecture mismatch: expected '$ELF_EXPECT' in '$FILE_INFO'" >&2
    exit 1
  fi
fi

# Validate desktop entry when desktop-file-validate is available
if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$REPO_ROOT/assets/icons/linux/pawsh.desktop"
fi

if [[ "$OUT_DIR" != /* ]]; then
  OUT_DIR="$REPO_ROOT/$OUT_DIR"
fi
mkdir -p "$OUT_DIR"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/pawsh-linux-pkg.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT

ICON_SRC="$REPO_ROOT/assets/icons/linux/hicolor"
DESKTOP_SRC="$REPO_ROOT/assets/icons/linux/pawsh.desktop"
SIZES=(16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512)

# 1. Portable tar.gz with self-contained install.sh
TAR_ROOT_NAME="pawsh-${VERSION}-linux-${ARCH}"
TAR_STAGE="$WORK_DIR/$TAR_ROOT_NAME"
mkdir -p "$TAR_STAGE/bin" "$TAR_STAGE/share/applications" "$TAR_STAGE/share/icons/hicolor/scalable/apps"

cp "$BIN_PATH" "$TAR_STAGE/bin/pawsh"
chmod 0755 "$TAR_STAGE/bin/pawsh"
cp "$DESKTOP_SRC" "$TAR_STAGE/share/applications/pawsh.desktop"
cp "$ICON_SRC/scalable/apps/pawsh.svg" "$TAR_STAGE/share/icons/hicolor/scalable/apps/pawsh.svg"
for size in "${SIZES[@]}"; do
  mkdir -p "$TAR_STAGE/share/icons/hicolor/$size/apps"
  cp "$ICON_SRC/$size/apps/pawsh.png" "$TAR_STAGE/share/icons/hicolor/$size/apps/pawsh.png"
done
cp "$REPO_ROOT/LICENSE" "$REPO_ROOT/README.md" "$REPO_ROOT/README_CN.md" "$TAR_STAGE/"

cat > "$TAR_STAGE/install.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

# Install Pawsh binary, freedesktop icons, and .desktop launcher.
# Usage:
#   ./install.sh                  # installs to ~/.local
#   PREFIX=/usr/local ./install.sh

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
BIN_DIR="${PREFIX%/}/bin"
DATA_DIR="${PREFIX%/}/share"

install -Dm755 "$SCRIPT_DIR/bin/pawsh" "$BIN_DIR/pawsh"
install -Dm644 "$SCRIPT_DIR/share/applications/pawsh.desktop" "$DATA_DIR/applications/pawsh.desktop"
install -Dm644 "$SCRIPT_DIR/share/icons/hicolor/scalable/apps/pawsh.svg" "$DATA_DIR/icons/hicolor/scalable/apps/pawsh.svg"
for size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do
  install -Dm644 "$SCRIPT_DIR/share/icons/hicolor/$size/apps/pawsh.png" "$DATA_DIR/icons/hicolor/$size/apps/pawsh.png"
done

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DATA_DIR/applications" >/dev/null 2>&1 || true
fi

echo "Installed Pawsh to $BIN_DIR/pawsh"
EOF
chmod 0755 "$TAR_STAGE/install.sh"

TAR_OUT="$OUT_DIR/Pawsh-${VERSION}-linux-${ARCH}.tar.gz"
tar -C "$WORK_DIR" -czf "$TAR_OUT" "$TAR_ROOT_NAME"
echo "Created tar.gz: $TAR_OUT"

# 2. Debian (.deb) and 3. RPM (.rpm) via nFPM
DEB_OUT="$OUT_DIR/Pawsh-${VERSION}-linux-${ARCH}.deb"
RPM_OUT="$OUT_DIR/Pawsh-${VERSION}-linux-${ARCH}.rpm"
NFPM_CONFIG="$WORK_DIR/nfpm.yaml"

VERSION="$VERSION" NFPM_ARCH="$NFPM_ARCH" BIN_PATH="$BIN_PATH" REPO_ROOT="$REPO_ROOT" \
  python3 - "$REPO_ROOT/packaging/linux/nfpm.yaml" "$NFPM_CONFIG" <<'PY'
import os, pathlib, sys
src, dst = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
text = src.read_text(encoding="utf-8")
for key in ("VERSION", "NFPM_ARCH", "BIN_PATH", "REPO_ROOT"):
    text = text.replace("${" + key + "}", os.environ[key])
if "${" in text:
    raise SystemExit(f"Unexpanded placeholder remains in rendered nfpm config:\n{text}")
dst.write_text(text, encoding="utf-8", newline="\n")
PY

nfpm pkg --config "$NFPM_CONFIG" --packager deb --target "$DEB_OUT"
nfpm pkg --config "$NFPM_CONFIG" --packager rpm --target "$RPM_OUT"
echo "Created .deb: $DEB_OUT"
echo "Created .rpm: $RPM_OUT"

# 4. AppImage
APPDIR="$WORK_DIR/Pawsh.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/scalable/apps"

cp "$BIN_PATH" "$APPDIR/usr/bin/pawsh"
chmod 0755 "$APPDIR/usr/bin/pawsh"
cp "$DESKTOP_SRC" "$APPDIR/pawsh.desktop"
cp "$DESKTOP_SRC" "$APPDIR/usr/share/applications/pawsh.desktop"
cp "$ICON_SRC/256x256/apps/pawsh.png" "$APPDIR/pawsh.png"
ln -sf pawsh.png "$APPDIR/.DirIcon"
cp "$ICON_SRC/scalable/apps/pawsh.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/pawsh.svg"
for size in "${SIZES[@]}"; do
  mkdir -p "$APPDIR/usr/share/icons/hicolor/$size/apps"
  cp "$ICON_SRC/$size/apps/pawsh.png" "$APPDIR/usr/share/icons/hicolor/$size/apps/pawsh.png"
done

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/pawsh" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

APPIMAGE_OUT="$OUT_DIR/Pawsh-${VERSION}-linux-${ARCH}.AppImage"
rm -f "$APPIMAGE_OUT"
APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$APPIMAGE_ARCH" \
  "$APPIMAGETOOL" --no-appstream "$APPDIR" "$APPIMAGE_OUT"
chmod 0755 "$APPIMAGE_OUT"
echo "Created AppImage: $APPIMAGE_OUT"
