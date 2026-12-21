#!/usr/bin/env bash
set -euo pipefail

# Install or uninstall the macOS Finder Quick Action / Service ("New Pawsh Tab at Folder").
#
# Usage:
#   ./packaging/macos/install-finder-service.sh [--install] [--services-dir DIR]
#   ./packaging/macos/install-finder-service.sh --uninstall [--services-dir DIR]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKFLOW_NAME="New Pawsh Tab at Folder.workflow"
SRC_WORKFLOW="$SCRIPT_DIR/$WORKFLOW_NAME"
SERVICES_DIR="${HOME}/Library/Services"
ACTION="install"

usage() {
  cat <<'EOF'
Install or uninstall the Pawsh Finder Quick Action ("New Pawsh Tab at Folder").

Usage:
  install-finder-service.sh [--install] [--services-dir <dir>]
  install-finder-service.sh --uninstall [--services-dir <dir>]

Options:
  --install             Install the Finder Quick Action (default)
  --uninstall, --remove Remove the Finder Quick Action from Services
  --services-dir <dir>  Target Services directory (default: ~/Library/Services)
  -h, --help            Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --install)
      ACTION="install"
      shift
      ;;
    --uninstall|--remove)
      ACTION="uninstall"
      shift
      ;;
    --services-dir)
      SERVICES_DIR="${2:-}"
      [[ -n "$SERVICES_DIR" ]] || { echo "Error: missing value for --services-dir" >&2; exit 1; }
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Error: unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

DEST_WORKFLOW="$SERVICES_DIR/$WORKFLOW_NAME"

refresh_services_cache() {
  if [[ -x "/System/Library/CoreServices/pbs" ]]; then
    /System/Library/CoreServices/pbs -flush >/dev/null 2>&1 || true
    /System/Library/CoreServices/pbs -update >/dev/null 2>&1 || true
  fi
}

if [[ "$ACTION" == "uninstall" ]]; then
  if [[ -e "$DEST_WORKFLOW" ]]; then
    rm -rf "$DEST_WORKFLOW"
    refresh_services_cache
    echo "Removed macOS Finder Service: $DEST_WORKFLOW"
  else
    echo "macOS Finder Service is not installed at: $DEST_WORKFLOW"
  fi
  exit 0
fi

if [[ ! -d "$SRC_WORKFLOW" ]]; then
  echo "Error: workflow bundle template not found at $SRC_WORKFLOW" >&2
  exit 1
fi

mkdir -p "$SERVICES_DIR"
rm -rf "$DEST_WORKFLOW"
cp -R "$SRC_WORKFLOW" "$DEST_WORKFLOW"
refresh_services_cache

echo "Installed macOS Finder Quick Action to: $DEST_WORKFLOW"
echo "Right-click any folder in Finder -> Services (or Quick Actions) -> New Pawsh Tab at Folder."
echo "If it does not appear immediately, enable it in System Settings -> Privacy & Security -> Extensions -> Finder."
