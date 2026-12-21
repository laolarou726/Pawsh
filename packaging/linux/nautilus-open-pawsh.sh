#!/usr/bin/env bash
set -euo pipefail

# Fallback Nautilus script for opening the selected or current folder in Pawsh
# (used when python3-nautilus is not installed).
# Install to: ~/.local/share/nautilus/scripts/Open in Pawsh here

decode_file_uri() {
  local uri="$1"
  if [[ "$uri" != file://* ]]; then
    return 1
  fi
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$uri" <<'PY'
import sys
from urllib.parse import unquote, urlparse
print(unquote(urlparse(sys.argv[1]).path))
PY
  else
    local raw="${uri#file://}"
    printf '%b\n' "${raw//%/\\x}"
  fi
}

TARGET=""

if [[ -n "${NAUTILUS_SCRIPT_SELECTED_FILE_PATHS:-}" ]]; then
  # Use the first selected path cleanly (preserving spaces).
  IFS= read -r TARGET <<< "$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS"
elif [[ -n "${NAUTILUS_SCRIPT_CURRENT_URI:-}" ]]; then
  TARGET="$(decode_file_uri "$NAUTILUS_SCRIPT_CURRENT_URI" || true)"
elif [[ $# -gt 0 ]]; then
  TARGET="$1"
fi

if [[ -z "$TARGET" ]]; then
  TARGET="$PWD"
fi

if [[ -e "$TARGET" && ! -d "$TARGET" ]]; then
  TARGET="$(dirname "$TARGET")"
fi

if [[ ! -d "$TARGET" ]]; then
  echo "Pawsh: target directory does not exist: $TARGET" >&2
  exit 1
fi

nohup pawsh --cwd "$TARGET" >/dev/null 2>&1 &
