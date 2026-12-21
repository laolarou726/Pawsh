#!/usr/bin/env bash
set -euo pipefail

# Unified installer / uninstaller for Pawsh Linux desktop & file-manager context menus:
#   - Base desktop entry (pawsh.desktop) & AppStream metainfo (io.github.pawsh.Pawsh.metainfo.xml)
#   - GNOME Nautilus (nautilus-python extension + fallback Nautilus script)
#   - KDE Dolphin (KIO ServiceMenu for Plasma 6 and Plasma 5)
#   - Xfce Thunar (custom action merged idempotently into uca.xml)
#
# Usage:
#   ./packaging/linux/install-context-menu.sh [--install] [--all | --nautilus --dolphin --thunar --desktop]
#   ./packaging/linux/install-context-menu.sh --uninstall [--all | --nautilus --dolphin --thunar --desktop]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ACTION="install"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}"

SELECTED_ANY=0
DO_DESKTOP=0
DO_NAUTILUS=0
DO_DOLPHIN=0
DO_THUNAR=0

usage() {
  cat <<'EOF'
Install or uninstall Pawsh Linux desktop & file-manager context menus.

Usage:
  install-context-menu.sh [--install | --uninstall] [TARGETS...] [OPTIONS]

Targets (default: install desktop + all detected file managers, or --all for all):
  --all                 Install/uninstall all integrations (desktop, Nautilus, Dolphin, Thunar)
  --desktop             Base pawsh.desktop & io.github.pawsh.Pawsh.metainfo.xml
  --nautilus            GNOME Nautilus extension + fallback script
  --dolphin             KDE Dolphin KIO ServiceMenu (Plasma 6 & Plasma 5)
  --thunar              Xfce Thunar custom action (uca.xml)

Options:
  --install             Install selected integrations (default)
  --uninstall, --remove Remove selected integrations cleanly
  --data-dir <dir>      Override XDG_DATA_HOME (default: ~/.local/share)
  --config-dir <dir>    Override XDG_CONFIG_HOME (default: ~/.config)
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
    --all)
      SELECTED_ANY=1
      DO_DESKTOP=1
      DO_NAUTILUS=1
      DO_DOLPHIN=1
      DO_THUNAR=1
      shift
      ;;
    --desktop)
      SELECTED_ANY=1
      DO_DESKTOP=1
      shift
      ;;
    --nautilus)
      SELECTED_ANY=1
      DO_NAUTILUS=1
      shift
      ;;
    --dolphin)
      SELECTED_ANY=1
      DO_DOLPHIN=1
      shift
      ;;
    --thunar)
      SELECTED_ANY=1
      DO_THUNAR=1
      shift
      ;;
    --data-dir)
      DATA_DIR="${2:-}"
      [[ -n "$DATA_DIR" ]] || { echo "Error: missing value for --data-dir" >&2; exit 1; }
      shift 2
      ;;
    --config-dir)
      CONFIG_DIR="${2:-}"
      [[ -n "$CONFIG_DIR" ]] || { echo "Error: missing value for --config-dir" >&2; exit 1; }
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

if [[ "$SELECTED_ANY" -eq 0 ]]; then
  DO_DESKTOP=1
  if [[ "$ACTION" == "uninstall" ]]; then
    DO_NAUTILUS=1
    DO_DOLPHIN=1
    DO_THUNAR=1
  else
    command -v nautilus >/dev/null 2>&1 && DO_NAUTILUS=1 || true
    command -v dolphin >/dev/null 2>&1 && DO_DOLPHIN=1 || true
    command -v thunar >/dev/null 2>&1 && DO_THUNAR=1 || true
    # If none of the file managers were detected in PATH, install all integrations cleanly.
    if [[ "$DO_NAUTILUS" -eq 0 && "$DO_DOLPHIN" -eq 0 && "$DO_THUNAR" -eq 0 ]]; then
      DO_NAUTILUS=1
      DO_DOLPHIN=1
      DO_THUNAR=1
    fi
  fi
fi

DATA_DIR="${DATA_DIR%/}"
CONFIG_DIR="${CONFIG_DIR%/}"

merge_thunar_action() {
  local mode="$1"
  local uca_file="$CONFIG_DIR/xfce4/thunar/uca.xml"
  local snippet_file="$SCRIPT_DIR/thunar-uca-pawsh.xml"

  if ! command -v python3 >/dev/null 2>&1; then
    echo "Warning: python3 not found; skipping Thunar uca.xml update ($uca_file)." >&2
    return 0
  fi

  python3 - "$mode" "$uca_file" "$snippet_file" <<'PY'
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

mode, uca_path_str, snippet_path_str = sys.argv[1], sys.argv[2], sys.argv[3]
uca_path = Path(uca_path_str)
snippet_path = Path(snippet_path_str)

snippet_root = ET.parse(snippet_path).getroot()
pawsh_action = snippet_root.find("action")
if pawsh_action is None:
    raise SystemExit("Invalid thunar-uca-pawsh.xml: missing <action> element")
unique_id = (pawsh_action.findtext("unique-id") or "").strip()

if uca_path.is_file():
    tree = ET.parse(uca_path)
    root = tree.getroot()
else:
    if mode == "uninstall":
        sys.exit(0)
    root = ET.Element("actions")
    tree = ET.ElementTree(root)

existing = [
    el
    for el in list(root.findall("action"))
    if (el.findtext("unique-id") or "").strip() == unique_id
    or (el.findtext("command") or "").strip() == "pawsh --cwd %f"
]
for el in existing:
    root.remove(el)

if mode == "install":
    root.append(pawsh_action)

uca_path.parent.mkdir(parents=True, exist_ok=True)
if hasattr(ET, "indent"):
    ET.indent(tree, space="  ")
tree.write(uca_path, encoding="utf-8", xml_declaration=True)
PY
}

refresh_desktop_db() {
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DATA_DIR/applications" >/dev/null 2>&1 || true
  fi
}

install_desktop() {
  install -Dm644 "$SCRIPT_DIR/pawsh.desktop" "$DATA_DIR/applications/pawsh.desktop"
  install -Dm644 "$SCRIPT_DIR/io.github.pawsh.Pawsh.metainfo.xml" \
    "$DATA_DIR/metainfo/io.github.pawsh.Pawsh.metainfo.xml"
  refresh_desktop_db
  echo "Installed desktop entry & AppStream metainfo into $DATA_DIR"
}

uninstall_desktop() {
  rm -f "$DATA_DIR/applications/pawsh.desktop"
  rm -f "$DATA_DIR/metainfo/io.github.pawsh.Pawsh.metainfo.xml"
  refresh_desktop_db
  echo "Removed desktop entry & AppStream metainfo from $DATA_DIR"
}

install_nautilus() {
  install -Dm644 "$SCRIPT_DIR/nautilus-open-pawsh.py" \
    "$DATA_DIR/nautilus-python/extensions/nautilus-open-pawsh.py"
  install -Dm755 "$SCRIPT_DIR/nautilus-open-pawsh.sh" \
    "$DATA_DIR/nautilus/scripts/Open in Pawsh here"
  echo "Installed Nautilus extension + fallback script into $DATA_DIR"
}

uninstall_nautilus() {
  rm -f "$DATA_DIR/nautilus-python/extensions/nautilus-open-pawsh.py"
  rm -f "$DATA_DIR/nautilus/scripts/Open in Pawsh here"
  echo "Removed Nautilus extension + fallback script from $DATA_DIR"
}

install_dolphin() {
  # Plasma 6 KIO ServiceMenu (executable bit avoids untrusted prompt) + Plasma 5 fallback
  install -Dm755 "$SCRIPT_DIR/pawsh-open-here.desktop" \
    "$DATA_DIR/kio/servicemenus/pawsh-open-here.desktop"
  install -Dm755 "$SCRIPT_DIR/pawsh-open-here.desktop" \
    "$DATA_DIR/kservices5/ServiceMenus/pawsh-open-here.desktop"
  echo "Installed KDE Dolphin ServiceMenu into $DATA_DIR"
}

uninstall_dolphin() {
  rm -f "$DATA_DIR/kio/servicemenus/pawsh-open-here.desktop"
  rm -f "$DATA_DIR/kservices5/ServiceMenus/pawsh-open-here.desktop"
  echo "Removed KDE Dolphin ServiceMenu from $DATA_DIR"
}

install_thunar() {
  merge_thunar_action install
  echo "Installed Thunar custom action in $CONFIG_DIR/xfce4/thunar/uca.xml"
}

uninstall_thunar() {
  merge_thunar_action uninstall
  echo "Removed Thunar custom action from $CONFIG_DIR/xfce4/thunar/uca.xml"
}

if [[ "$ACTION" == "install" ]]; then
  if [[ "$DO_DESKTOP" -eq 1 ]]; then install_desktop; fi
  if [[ "$DO_NAUTILUS" -eq 1 ]]; then install_nautilus; fi
  if [[ "$DO_DOLPHIN" -eq 1 ]]; then install_dolphin; fi
  if [[ "$DO_THUNAR" -eq 1 ]]; then install_thunar; fi
else
  if [[ "$DO_DESKTOP" -eq 1 ]]; then uninstall_desktop; fi
  if [[ "$DO_NAUTILUS" -eq 1 ]]; then uninstall_nautilus; fi
  if [[ "$DO_DOLPHIN" -eq 1 ]]; then uninstall_dolphin; fi
  if [[ "$DO_THUNAR" -eq 1 ]]; then uninstall_thunar; fi
fi
