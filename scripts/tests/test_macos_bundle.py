"""Unit tests for macOS Pawsh.app Info.plist TCC declarations, localizations, entitlements, and bundler."""

from __future__ import annotations

import plistlib
import re
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
MACOS_ASSETS_DIR = REPO_ROOT / "assets" / "icons" / "macos"
INFO_PLIST_PATH = MACOS_ASSETS_DIR / "Info.plist"
ENTITLEMENTS_PLIST_PATH = MACOS_ASSETS_DIR / "entitlements.plist"
BUNDLE_SCRIPT_PATH = REPO_ROOT / "scripts" / "bundle-macos.sh"

REQUIRED_TCC_USAGE_KEYS = {
    "NSAppleEventsUsageDescription",
    "NSAppleMusicUsageDescription",
    "NSAudioCaptureUsageDescription",
    "NSBluetoothAlwaysUsageDescription",
    "NSBluetoothPeripheralUsageDescription",
    "NSCalendarsFullAccessUsageDescription",
    "NSCalendarsUsageDescription",
    "NSCalendarsWriteOnlyAccessUsageDescription",
    "NSCameraUsageDescription",
    "NSContactsUsageDescription",
    "NSDesktopFolderUsageDescription",
    "NSDocumentsFolderUsageDescription",
    "NSDownloadsFolderUsageDescription",
    "NSFileProviderDomainUsageDescription",
    "NSFocusStatusUsageDescription",
    "NSHomeKitUsageDescription",
    "NSLocalNetworkUsageDescription",
    "NSLocationAlwaysAndWhenInUseUsageDescription",
    "NSLocationAlwaysUsageDescription",
    "NSLocationUsageDescription",
    "NSLocationWhenInUseUsageDescription",
    "NSMicrophoneUsageDescription",
    "NSMotionUsageDescription",
    "NSNetworkVolumesUsageDescription",
    "NSPhotoLibraryAddUsageDescription",
    "NSPhotoLibraryUsageDescription",
    "NSRemindersFullAccessUsageDescription",
    "NSRemindersUsageDescription",
    "NSRemovableVolumesUsageDescription",
    "NSSiriUsageDescription",
    "NSSpeechRecognitionUsageDescription",
    "NSSystemAdministrationUsageDescription",
}

EXPECTED_HARDENED_RUNTIME_ENTITLEMENTS = {
    "com.apple.security.automation.apple-events",
    "com.apple.security.device.audio-input",
    "com.apple.security.device.camera",
    "com.apple.security.personal-information.addressbook",
    "com.apple.security.personal-information.calendars",
    "com.apple.security.personal-information.location",
    "com.apple.security.personal-information.photos-library",
}

STRINGS_ENTRY_RE = re.compile(
    r'^"((?:[^"\\]|\\.)+)"\s*=\s*"((?:[^"\\]|\\.)+)";$'
)


def parse_apple_strings(path: Path) -> dict[str, str]:
    """Strictly parse a UTF-8 Apple `.strings` file (`"Key" = "Value";`)."""
    raw = path.read_bytes()
    if raw.startswith(b"\xef\xbb\xbf"):
        raise AssertionError(f"{path} must be UTF-8 without BOM")
    if b"\r\n" in raw:
        raise AssertionError(f"{path} must use LF line endings")

    text = raw.decode("utf-8")
    parsed: dict[str, str] = {}
    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        line = raw_line.strip()
        if not line or line.startswith("//"):
            continue
        match = STRINGS_ENTRY_RE.match(line)
        if not match:
            raise AssertionError(
                f"{path}:{line_no}: invalid .strings entry: {raw_line!r}"
            )
        key, value = match.group(1), match.group(2)
        if key in parsed:
            raise AssertionError(f"{path}:{line_no}: duplicate key {key!r}")
        parsed[key] = value
    return parsed


class MacOsBundleTests(unittest.TestCase):
    def test_info_plist_declares_tcc_usage_descriptions_for_subprocesses(self) -> None:
        raw = INFO_PLIST_PATH.read_bytes()
        self.assertNotIn(b"\r\n", raw, "Info.plist must use LF line endings")

        # Validate both as well-formed XML and as an Apple property list.
        ET.fromstring(raw)
        plist = plistlib.loads(raw)

        self.assertEqual(plist["CFBundleIdentifier"], "dev.pawsh.Pawsh")
        self.assertEqual(plist["CFBundleExecutable"], "pawsh")
        self.assertEqual(plist["CFBundleDevelopmentRegion"], "en")
        self.assertEqual(plist["CFBundleLocalizations"], ["en", "zh-Hans"])
        self.assertEqual(plist["LSMinimumSystemVersion"], "14.0")
        # Never opt out of macOS 26+/27+ Liquid Glass window chrome & traffic-light styling.
        self.assertNotIn("UIDesignRequiresCompatibility", plist)

        present_usage_keys = {
            k for k in plist if k.endswith("UsageDescription")
        }
        missing = REQUIRED_TCC_USAGE_KEYS - present_usage_keys
        self.assertEqual(
            missing,
            set(),
            f"Info.plist missing macOS TCC usage description keys: {sorted(missing)}",
        )

        for key in sorted(present_usage_keys):
            value = plist[key]
            self.assertIsInstance(value, str, f"{key} must be a string")
            self.assertTrue(value.strip(), f"{key} must not be blank")
            self.assertEqual(value, value.strip(), f"{key} must not have outer whitespace")

    def test_localized_infoplist_strings_match_info_plist_keys(self) -> None:
        plist = plistlib.loads(INFO_PLIST_PATH.read_bytes())
        expected_keys = {k for k in plist if k.endswith("UsageDescription")}

        for locale in plist["CFBundleLocalizations"]:
            strings_path = MACOS_ASSETS_DIR / f"{locale}.lproj" / "InfoPlist.strings"
            self.assertTrue(
                strings_path.is_file(),
                f"Missing localized InfoPlist.strings for {locale}: {strings_path}",
            )
            entries = parse_apple_strings(strings_path)
            self.assertEqual(
                set(entries.keys()),
                expected_keys,
                f"{strings_path} keys must match Info.plist *UsageDescription keys",
            )
            for key, value in entries.items():
                self.assertTrue(value.strip(), f"{strings_path}: blank value for {key}")
                if locale == "zh-Hans":
                    self.assertTrue(
                        any("\u4e00" <= ch <= "\u9fff" for ch in value),
                        f"{strings_path}: {key} should be localized to Simplified Chinese",
                    )

    def test_entitlements_plist_contains_unrestricted_hardened_runtime_keys(self) -> None:
        raw = ENTITLEMENTS_PLIST_PATH.read_bytes()
        self.assertNotIn(b"\r\n", raw, "entitlements.plist must use LF line endings")

        ET.fromstring(raw)
        entitlements = plistlib.loads(raw)

        self.assertEqual(
            set(entitlements.keys()),
            EXPECTED_HARDENED_RUNTIME_ENTITLEMENTS,
        )
        # Terminal emulators must never enable App Sandbox or restricted sandbox-only keys.
        self.assertNotIn("com.apple.security.app-sandbox", entitlements)
        self.assertNotIn("com.apple.security.device.bluetooth", entitlements)

        for key, value in entitlements.items():
            self.assertIs(value, True, f"Entitlement {key} must be boolean True")

    def test_bundle_macos_script_packages_lproj_and_handles_entitlements(self) -> None:
        raw = BUNDLE_SCRIPT_PATH.read_bytes()
        self.assertNotIn(b"\r\n", raw, "bundle-macos.sh must use LF line endings")
        text = raw.decode("utf-8")

        self.assertTrue(text.startswith("#!/usr/bin/env bash\n"))
        self.assertIn("set -euo pipefail", text)
        self.assertIn("*.lproj", text)
        self.assertIn("$APP_BUNDLE/Contents/Resources/", text)
        self.assertIn('plutil -lint "$APP_BUNDLE/Contents/Info.plist"', text)
        self.assertIn("InfoPlist.strings", text)
        self.assertIn("assets/icons/macos/entitlements.plist", text)
        self.assertIn("--entitlements", text)
        self.assertIn("--hardened-runtime", text)
        self.assertIn("--no-hardened-runtime", text)
        self.assertIn("--options runtime", text)
        # Ad-hoc default signing (`--sign "-"`) must only opt into Hardened Runtime when
        # explicitly requested or when signing with a non-ad-hoc certificate identity.
        self.assertIn('"$HARDENED_RUNTIME" == "auto" && "$SIGN_IDENTITY" != "-"', text)
        # Ensure local builds target macOS 14.0+ while linking against the active macOS SDK
        # and warn if an older SDK (< 26) would force legacy pre-Liquid Glass window chrome.
        self.assertIn('MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"', text)
        self.assertIn("xcrun --sdk macosx --show-sdk-path", text)
        self.assertIn("vtool -show-build", text)

    def test_macos_workflows_link_against_liquid_glass_sdks(self) -> None:
        for rel_path in (
            ".github/workflows/ci.yml",
            ".github/workflows/release.yml",
        ):
            workflow_path = REPO_ROOT / rel_path
            text = workflow_path.read_text(encoding="utf-8")
            self.assertNotIn(
                "os: macos-15",
                text,
                f"{rel_path} must not build macOS binaries on macos-15 (links against pre-Liquid Glass SDK 15)",
            )
            self.assertIn(
                "os: xcode-27",
                text,
                f"{rel_path} must build macos-arm64 on xcode-27 so binaries link against the macOS 27 SDK",
            )
            self.assertIn(
                "os: macos-26-intel",
                text,
                f"{rel_path} must build macos-x86_64 on macos-26-intel so binaries link against the macOS 26 SDK",
            )
            self.assertIn(
                'MACOSX_DEPLOYMENT_TARGET="14.0"',
                text,
                f"{rel_path} must align MACOSX_DEPLOYMENT_TARGET with LSMinimumSystemVersion (14.0)",
            )


if __name__ == "__main__":
    unittest.main()
