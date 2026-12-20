#!/usr/bin/env bash
set -euo pipefail

# Assemble a native macOS Pawsh.app bundle with adaptive Light/Dark Liquid Glass Assets.car
# and backwards-compatible AppIcon.icns.
#
# Usage:
#   ./scripts/bundle-macos.sh              # builds release binary & bundles target/bundle/Pawsh.app
#   ./scripts/bundle-macos.sh --debug      # bundles debug binary instead
#   ./scripts/bundle-macos.sh --no-build   # reuses existing compiled binary

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="release"
BUILD=1

for arg in "$@"; do
  case "$arg" in
    --debug) PROFILE="debug" ;;
    --no-build) BUILD=0 ;;
    *)
      echo "Unknown option: $arg" >&2
      exit 1
      ;;
  esac
done

if [[ "$BUILD" -eq 1 ]]; then
  if [[ "$PROFILE" == "release" ]]; then
    cargo build --release -p pawsh-app --bin pawsh --manifest-path "$REPO_ROOT/Cargo.toml"
  else
    cargo build -p pawsh-app --bin pawsh --manifest-path "$REPO_ROOT/Cargo.toml"
  fi
fi

BIN_PATH="$REPO_ROOT/target/$PROFILE/pawsh"
if [[ ! -x "$BIN_PATH" ]]; then
  echo "Binary not found at $BIN_PATH" >&2
  exit 1
fi

APP_BUNDLE="$REPO_ROOT/target/bundle/Pawsh.app"
rm -rf "$APP_BUNDLE"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"

cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/pawsh"
cp "$REPO_ROOT/assets/icons/macos/Info.plist" "$APP_BUNDLE/Contents/Info.plist"
cp "$REPO_ROOT/assets/icons/macos/Assets.car" "$APP_BUNDLE/Contents/Resources/Assets.car"
cp "$REPO_ROOT/assets/icons/macos/AppIcon.icns" "$APP_BUNDLE/Contents/Resources/AppIcon.icns"

# Touch bundle root so macOS LaunchServices / Finder immediately refreshes icon caches
touch "$APP_BUNDLE"

echo "Bundled $APP_BUNDLE (with adaptive Light/Dark Assets.car + AppIcon.icns)"
