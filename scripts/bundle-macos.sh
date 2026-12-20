#!/usr/bin/env bash
set -euo pipefail

# Assemble a native macOS Pawsh.app bundle with adaptive Light/Dark Liquid Glass Assets.car
# and backwards-compatible AppIcon.icns, with optional code signing and DMG packaging.
#
# Usage:
#   ./scripts/bundle-macos.sh                          # builds release binary & bundles target/bundle/Pawsh.app
#   ./scripts/bundle-macos.sh --debug                  # bundles debug binary instead
#   ./scripts/bundle-macos.sh --no-build               # reuses existing compiled binary
#   ./scripts/bundle-macos.sh --no-build \
#     --target aarch64-apple-darwin \
#     --version 0.1.0 \
#     --dmg dist/Pawsh-0.1.0-macos-arm64.dmg

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="release"
BUILD=1
TARGET=""
VERSION=""
OUT_DIR="$REPO_ROOT/target/bundle"
SIGN_IDENTITY="-"
DO_SIGN=1
DMG_PATH=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --debug)
      PROFILE="debug"
      shift
      ;;
    --no-build)
      BUILD=0
      shift
      ;;
    --target)
      TARGET="${2:-}"
      [[ -n "$TARGET" ]] || { echo "Missing value for --target" >&2; exit 1; }
      shift 2
      ;;
    --version)
      VERSION="${2:-}"
      [[ -n "$VERSION" ]] || { echo "Missing value for --version" >&2; exit 1; }
      shift 2
      ;;
    --out)
      OUT_DIR="${2:-}"
      [[ -n "$OUT_DIR" ]] || { echo "Missing value for --out" >&2; exit 1; }
      shift 2
      ;;
    --sign)
      SIGN_IDENTITY="${2:-}"
      [[ -n "$SIGN_IDENTITY" ]] || { echo "Missing value for --sign" >&2; exit 1; }
      DO_SIGN=1
      shift 2
      ;;
    --no-sign)
      DO_SIGN=0
      shift
      ;;
    --dmg)
      DMG_PATH="${2:-}"
      [[ -n "$DMG_PATH" ]] || { echo "Missing value for --dmg" >&2; exit 1; }
      shift 2
      ;;
    -h|--help)
      sed -n '4,14p' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [[ "$BUILD" -eq 1 ]]; then
  BUILD_ARGS=(-p pawsh-app --bin pawsh --manifest-path "$REPO_ROOT/Cargo.toml")
  if [[ "$PROFILE" == "release" ]]; then
    BUILD_ARGS=(--release "${BUILD_ARGS[@]}")
  fi
  if [[ -n "$TARGET" ]]; then
    BUILD_ARGS=(--target "$TARGET" "${BUILD_ARGS[@]}")
  fi
  cargo build "${BUILD_ARGS[@]}"
fi

if [[ -n "$TARGET" ]]; then
  BIN_PATH="$REPO_ROOT/target/$TARGET/$PROFILE/pawsh"
else
  BIN_PATH="$REPO_ROOT/target/$PROFILE/pawsh"
fi

if [[ ! -x "$BIN_PATH" ]]; then
  echo "Binary not found or not executable at $BIN_PATH" >&2
  exit 1
fi

# Verify Mach-O architecture when an explicit target triple is provided
if [[ -n "$TARGET" ]]; then
  EXPECTED_ARCH=""
  case "$TARGET" in
    aarch64-apple-darwin) EXPECTED_ARCH="arm64" ;;
    x86_64-apple-darwin) EXPECTED_ARCH="x86_64" ;;
  esac
  if [[ -n "$EXPECTED_ARCH" ]] && command -v lipo >/dev/null 2>&1; then
    ACTUAL_INFO="$(lipo -info "$BIN_PATH")"
    echo "Mach-O info: $ACTUAL_INFO"
    if [[ "$ACTUAL_INFO" != *"$EXPECTED_ARCH"* ]]; then
      echo "Architecture mismatch: expected $EXPECTED_ARCH in '$ACTUAL_INFO'" >&2
      exit 1
    fi
  fi
fi

mkdir -p "$OUT_DIR"
APP_BUNDLE="$OUT_DIR/Pawsh.app"
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/pawsh"
chmod +x "$APP_BUNDLE/Contents/MacOS/pawsh"
cp "$REPO_ROOT/assets/icons/macos/Info.plist" "$APP_BUNDLE/Contents/Info.plist"
cp "$REPO_ROOT/assets/icons/macos/Assets.car" "$APP_BUNDLE/Contents/Resources/Assets.car"
cp "$REPO_ROOT/assets/icons/macos/AppIcon.icns" "$APP_BUNDLE/Contents/Resources/AppIcon.icns"

# Stamp bundle version metadata into the copied Info.plist only (never mutate source assets)
if [[ -n "$VERSION" ]]; then
  PLIST_PATH="$APP_BUNDLE/Contents/Info.plist"
  NUMERIC_VERSION="${VERSION%%-*}"
  NUMERIC_VERSION="${NUMERIC_VERSION%%+*}"
  if [[ -x /usr/libexec/PlistBuddy ]]; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" "$PLIST_PATH"
    /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $NUMERIC_VERSION" "$PLIST_PATH"
  else
    echo "Warning: /usr/libexec/PlistBuddy not found; skipping Info.plist version update" >&2
  fi
fi

# Touch bundle root so macOS LaunchServices / Finder immediately refreshes icon caches
touch "$APP_BUNDLE"

# Sign bundle (ad-hoc by default; required for execution on Apple Silicon)
if [[ "$DO_SIGN" -eq 1 ]]; then
  echo "Signing $APP_BUNDLE with identity '$SIGN_IDENTITY'..."
  codesign --force --deep --sign "$SIGN_IDENTITY" "$APP_BUNDLE"
  codesign --verify --deep --strict "$APP_BUNDLE"
  echo "Code signature verified."
fi

echo "Bundled $APP_BUNDLE (with adaptive Light/Dark Assets.car + AppIcon.icns)"

# Optionally package into a compressed UDZO DMG installer
if [[ -n "$DMG_PATH" ]]; then
  DMG_PARENT="$(dirname "$DMG_PATH")"
  mkdir -p "$DMG_PARENT"
  rm -f "$DMG_PATH"

  VOL_NAME="Pawsh"
  if [[ -n "$VERSION" ]]; then
    VOL_NAME="Pawsh $VERSION"
  fi

  STAGING="$(mktemp -d "${TMPDIR:-/tmp}/pawsh-dmg-staging.XXXXXX")"
  trap 'rm -rf "$STAGING"' EXIT

  cp -R "$APP_BUNDLE" "$STAGING/Pawsh.app"
  ln -s /Applications "$STAGING/Applications"

  ATTEMPT=1
  MAX_ATTEMPTS=3
  until hdiutil create -volname "$VOL_NAME" -srcfolder "$STAGING" -ov -format UDZO "$DMG_PATH"; do
    if [[ "$ATTEMPT" -ge "$MAX_ATTEMPTS" ]]; then
      echo "Failed to create DMG after $MAX_ATTEMPTS attempts: $DMG_PATH" >&2
      exit 1
    fi
    echo "hdiutil create failed (attempt $ATTEMPT/$MAX_ATTEMPTS); retrying in 3s..." >&2
    ATTEMPT=$((ATTEMPT + 1))
    sleep 3
  done

  echo "Created DMG: $DMG_PATH"
fi
