"""Check the Web producer's source inputs and toolchain selection."""

import shutil
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from distribution import npm_package


class WebPackageInputsTests(unittest.TestCase):
    def test_rust_sources_use_the_compiler_commit_across_sysroot_aliases(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            sysroot = root / "toolchain alias"
            source = sysroot / "lib/rustlib/src/rust"
            resolved_source = root / "installed toolchain/lib/rustlib/src/rust"
            commit = "a" * 40
            version = "rustc 1.100.0 (aaaaaaaaa 2026-01-01)"
            with (
                patch.object(Path, "resolve", return_value=resolved_source),
                patch.object(
                    npm_package.subprocess,
                    "check_output",
                    side_effect=[f"{version}\ncommit-hash: {commit}\n", f"{sysroot}\n"],
                ),
            ):
                compiler, remaps = npm_package.rustc_version_and_remaps(
                    "rustc", root, {}, "1.100.0"
                )
            self.assertEqual(compiler, version)
            self.assertEqual(
                remaps,
                [
                    f"--remap-path-prefix={path}=/rustc/{commit}"
                    for path in (source, resolved_source)
                ],
            )

    def test_portable_data_and_tooling_pin_change_the_source_inventory(self):
        checkout = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "source"
            for name in npm_package.inputs(checkout):
                if name.startswith("@sdk-tooling/"):
                    continue
                target = source / name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(checkout / name, target)
            name = "crates/rendering/src/data/fixture.txt"
            asset = source / name
            asset.parent.mkdir()
            asset.write_bytes(b"first snapshot")
            manifest = source / "sdk-tooling.toml"
            manifest.write_text(f'[tooling]\nrevision = "{"a" * 40}"\n', encoding="utf-8")
            before = npm_package.inputs(source)
            asset.write_bytes(b"second snapshot")
            after = npm_package.inputs(source)
            self.assertEqual({key for key in before if before[key] != after[key]}, {name})
            manifest.write_text(f'[tooling]\nrevision = "{"b" * 40}"\n', encoding="utf-8")
            updated = npm_package.inputs(source)
            self.assertEqual({key for key in after if after[key] != updated[key]}, {manifest.name})

    def test_verified_package_requires_the_current_producer_sources(self):
        with (
            patch.object(npm_package, "package_data", return_value={"inputs": {}}),
            patch.object(npm_package, "inputs", return_value={"Cargo.lock": "changed"}),
            self.assertRaisesRegex(SystemExit, "SDK sources changed"),
        ):
            npm_package.verify_package(Path("package"), Path("source"))
