"""Nautilus-Python context menu extension for opening folders in Pawsh.

Compatible with both Nautilus 4.0 (GTK4 / GNOME 43+) and Nautilus 3.0 (GTK3).
Install to: ~/.local/share/nautilus-python/extensions/nautilus-open-pawsh.py
"""

from __future__ import annotations

import locale
import os
import subprocess
from urllib.parse import unquote, urlparse

import gi

try:
    gi.require_version("Nautilus", "4.0")
except ValueError:
    gi.require_version("Nautilus", "3.0")

from gi.repository import GObject, Nautilus  # type: ignore[import-not-found]


def _is_zh_locale() -> bool:
    for env_key in ("LC_ALL", "LC_MESSAGES", "LANG"):
        val = os.environ.get(env_key, "")
        if val:
            return val.lower().startswith("zh")
    loc = locale.getlocale()[0] or ""
    return loc.lower().startswith("zh")


def _menu_label() -> str:
    return "在此处用 Pawsh 打开" if _is_zh_locale() else "Open in Pawsh here"


def _menu_tip() -> str:
    return (
        "在当前目录中打开 Pawsh 终端"
        if _is_zh_locale()
        else "Open a new Pawsh terminal in this folder"
    )


def _extract_local_directory(file_info: object) -> str | None:
    uri = getattr(file_info, "get_uri", lambda: "")()
    if not uri or not uri.startswith("file://"):
        return None
    parsed = urlparse(uri)
    path = unquote(parsed.path)
    if not path:
        return None
    is_dir = getattr(file_info, "is_directory", None)
    if callable(is_dir) and not is_dir():
        path = os.path.dirname(path)
    return path if os.path.isdir(path) else None


def _launch_pawsh(directory: str) -> None:
    subprocess.Popen(
        ["pawsh", "--cwd", directory],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )


class OpenInPawshExtension(GObject.GObject, Nautilus.MenuProvider):
    """Adds 'Open in Pawsh here' to Nautilus folder & background context menus."""

    def _make_item(self, item_name: str, directory: str) -> Nautilus.MenuItem:
        item = Nautilus.MenuItem(
            name=item_name,
            label=_menu_label(),
            tip=_menu_tip(),
            icon="pawsh",
        )
        item.connect("activate", self._on_activate, directory)
        return item

    def _on_activate(self, _menu_item: object, directory: str) -> None:
        _launch_pawsh(directory)

    def get_file_items(self, *args: object) -> list[Nautilus.MenuItem]:
        # Nautilus 4 passes (files,); Nautilus 3 passes (window, files).
        files = args[-1] if args else []
        if not isinstance(files, (list, tuple)) or len(files) != 1:
            return []
        target = files[0]
        is_dir = getattr(target, "is_directory", None)
        if not callable(is_dir) or not is_dir():
            return []
        directory = _extract_local_directory(target)
        if not directory:
            return []
        return [self._make_item("Pawsh::open_folder", directory)]

    def get_background_items(self, *args: object) -> list[Nautilus.MenuItem]:
        # Nautilus 4 passes (current_folder,); Nautilus 3 passes (window, current_folder).
        folder = args[-1] if args else None
        if folder is None:
            return []
        directory = _extract_local_directory(folder)
        if not directory:
            return []
        return [self._make_item("Pawsh::open_background", directory)]
