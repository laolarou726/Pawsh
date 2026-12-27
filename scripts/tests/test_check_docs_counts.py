"""Unit tests for scripts/check-docs-counts.py."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "check-docs-counts.py"


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


docs_mod = _load_module("check_docs_counts", SCRIPT_PATH)


def _create_synthetic_repo(
    root: Path,
    *,
    readme_en: str | None = None,
    readme_cn: str | None = None,
    arch_md: str | None = None,
) -> None:
    """Create a minimal synthetic Pawsh workspace (2 core crates, 3 plugins = 5 crates)."""
    (root / "Cargo.toml").write_text(
        """[workspace]
members = [
    "crates/pawsh-core",
    "crates/pawsh-app",
    "plugins/pawsh-plugin-ssh",
    "plugins/pawsh-plugin-rdp",
    "plugins/pawsh-plugin-history",
]
""",
        encoding="utf-8",
    )

    plugin_defs = [
        ("plugins/pawsh-plugin-ssh", "pawsh.ssh"),
        ("plugins/pawsh-plugin-rdp", "pawsh.rdp"),
        ("plugins/pawsh-plugin-history", "pawsh.history"),
    ]
    for member, pid in plugin_defs:
        src = root / member / "src"
        src.mkdir(parents=True, exist_ok=True)
        (src / "lib.rs").write_text(
            f'pub const PLUGIN_ID: &str = "{pid}";\n', encoding="utf-8"
        )

    default_readme_en = """# Pawsh
![3 Modular Plugins](https://img.shields.io/badge/Plugins-3%20Built--in%20%2B%20WASM%2FLua-10b981)
Built on **2 core crates** (**5 workspace crates** total) and **3 modular built-in plugins**:
- SSH (`pawsh.ssh`)
- RDP (`pawsh.rdp`)
- History (`pawsh.history`)
"""
    default_readme_cn = """# Pawsh
![3 个内置插件](https://img.shields.io/badge/Plugins-3%20Built--in%20%2B%20WASM%2FLua-10b981)
包含 **2 个核心 crate**（工作区共 **5 个 crate**）与 **3 个可随时开关的内置插件**：
- SSH（`pawsh.ssh`）
- RDP（`pawsh.rdp`）
- History（`pawsh.history`）
"""
    default_arch = """# Pawsh Architecture
The **5-crate workspace** contains **2 core crates** and **3 built-in Layer-3 plugins** (`plugins/pawsh-plugin-*`, 3 Crates).
- `pawsh-core`, `pawsh-app`
- `pawsh-plugin-ssh` (`pawsh.ssh`)
- `pawsh-plugin-rdp` (`pawsh.rdp`)
- `pawsh-plugin-history` (`pawsh.history`)
"""

    (root / "docs").mkdir(parents=True, exist_ok=True)
    (root / "README.md").write_text(
        default_readme_en if readme_en is None else readme_en, encoding="utf-8"
    )
    (root / "README_CN.md").write_text(
        default_readme_cn if readme_cn is None else readme_cn, encoding="utf-8"
    )
    (root / "docs" / "architecture.md").write_text(
        default_arch if arch_md is None else arch_md, encoding="utf-8"
    )


class DocsCountsTests(unittest.TestCase):
    def test_real_repository_passes(self) -> None:
        inv, errors = docs_mod.verify_docs(REPO_ROOT)
        self.assertEqual(errors, [], f"Real repo docs errors: {errors}")
        self.assertGreaterEqual(len(inv.core_crates), 12)
        self.assertGreaterEqual(len(inv.plugins), 36)
        self.assertEqual(inv.total_crates, len(inv.core_crates) + len(inv.plugins))

    def test_matching_synthetic_repo_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _create_synthetic_repo(root)
            inv, errors = docs_mod.verify_docs(root)
            self.assertEqual(errors, [])
            self.assertEqual(len(inv.core_crates), 2)
            self.assertEqual(len(inv.plugins), 3)
            self.assertEqual(inv.total_crates, 5)

            proc = subprocess.run(
                [sys.executable, str(SCRIPT_PATH), "--root", str(root)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("OK:", proc.stdout)

    def test_stale_plugin_count_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stale_en = """# Pawsh
![34 Modular Plugins](https://img.shields.io/badge/Plugins-34%20Built--in-10b981)
Built on **2 core crates** (**5 workspace crates** total) and **34 built-in plugins**:
- `pawsh.ssh`, `pawsh.rdp`, `pawsh.history`
"""
            _create_synthetic_repo(root, readme_en=stale_en)
            _, errors = docs_mod.verify_docs(root)
            self.assertTrue(
                any("README.md" in e and "stale built-in plugin count `34`" in e for e in errors),
                f"Expected stale plugin count error, got: {errors}",
            )

            proc = subprocess.run(
                [sys.executable, str(SCRIPT_PATH), "--root", str(root)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            self.assertIn("stale built-in plugin count", proc.stderr)

    def test_stale_crate_count_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stale_arch = """# Pawsh Architecture
The **42-crate workspace** contains **10 core crates** and **3 built-in Layer-3 plugins**.
- `pawsh-core`, `pawsh-app`
- `pawsh-plugin-ssh` (`pawsh.ssh`), `pawsh-plugin-rdp` (`pawsh.rdp`), `pawsh-plugin-history` (`pawsh.history`)
"""
            _create_synthetic_repo(root, arch_md=stale_arch)
            _, errors = docs_mod.verify_docs(root)
            self.assertTrue(
                any("stale core crate count `10`" in e for e in errors),
                f"Expected stale core crate count error, got: {errors}",
            )
            self.assertTrue(
                any("stale workspace crate count `42`" in e for e in errors),
                f"Expected stale workspace crate count error, got: {errors}",
            )

    def test_missing_plugin_entry_fails_across_docs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            missing_cn = """# Pawsh
![3 个内置插件](https://img.shields.io/badge/Plugins-3%20Built--in-10b981)
包含 **2 个核心 crate**（工作区共 **5 个 crate**）与 **3 个内置插件**：
- SSH（`pawsh.ssh`）
- RDP（`pawsh.rdp`）
"""
            missing_arch = """# Pawsh Architecture
The **5-crate workspace** contains **2 core crates** and **3 built-in plugins**.
- `pawsh-core`, `pawsh-app`
- `pawsh-plugin-ssh` (`pawsh.ssh`), `pawsh-plugin-history` (`pawsh.history`)
"""
            _create_synthetic_repo(root, readme_cn=missing_cn, arch_md=missing_arch)
            _, errors = docs_mod.verify_docs(root)
            self.assertTrue(
                any("README_CN.md" in e and "pawsh.history" in e for e in errors),
                f"Expected missing pawsh.history error in README_CN.md, got: {errors}",
            )
            self.assertTrue(
                any("docs/architecture.md" in e and "pawsh.rdp" in e for e in errors),
                f"Expected missing pawsh.rdp error in docs/architecture.md, got: {errors}",
            )
            self.assertTrue(
                any("docs/architecture.md" in e and "pawsh-plugin-rdp" in e for e in errors),
                f"Expected missing pawsh-plugin-rdp crate error, got: {errors}",
            )

    def test_missing_core_crate_in_architecture_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            missing_core_arch = """# Pawsh Architecture
The **5-crate workspace** contains **2 core crates** and **3 built-in plugins**.
- `pawsh-core`
- `pawsh-plugin-ssh` (`pawsh.ssh`), `pawsh-plugin-rdp` (`pawsh.rdp`), `pawsh-plugin-history` (`pawsh.history`)
"""
            _create_synthetic_repo(root, arch_md=missing_core_arch)
            _, errors = docs_mod.verify_docs(root)
            self.assertTrue(
                any("missing 1 core crate name(s): pawsh-app" in e for e in errors),
                f"Expected missing pawsh-app error, got: {errors}",
            )

    def test_prefix_plugin_id_does_not_mask_missing_sibling(self) -> None:
        """Ensure `pawsh.ssh_tunnels` does not satisfy a check for `pawsh.ssh` or vice versa."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _create_synthetic_repo(root)
            # Replace `pawsh.ssh` with `pawsh.ssh_tunnels` in README.md.
            readme_path = root / "README.md"
            readme_path.write_text(
                readme_path.read_text(encoding="utf-8").replace(
                    "pawsh.ssh", "pawsh.ssh_tunnels"
                ),
                encoding="utf-8",
            )
            _, errors = docs_mod.verify_docs(root)
            self.assertTrue(
                any("README.md" in e and "pawsh.ssh" in e for e in errors),
                f"Expected exact-token check to catch missing pawsh.ssh, got: {errors}",
            )

    def test_stale_feature_gated_plugin_count_in_architecture_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stale_arch = """# Pawsh Architecture
The **5-crate workspace** contains **2 core crates** and **3 built-in Layer-3 plugins** (+ 34 optional feature-gated plugins in bootstrap.rs).
- `pawsh-core`, `pawsh-app`
- `pawsh-plugin-ssh` (`pawsh.ssh`), `pawsh-plugin-rdp` (`pawsh.rdp`), `pawsh-plugin-history` (`pawsh.history`)
"""
            _create_synthetic_repo(root, arch_md=stale_arch)
            _, errors = docs_mod.verify_docs(root)
            self.assertTrue(
                any("stale built-in plugin count `34`" in e for e in errors),
                f"Expected stale feature-gated plugin count error, got: {errors}",
            )


if __name__ == "__main__":
    unittest.main()
