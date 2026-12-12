"""Check that Web package provenance binds the source and shipped package."""

import hashlib
import json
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

    def test_single_provenance_binds_its_literal_bytes_and_exact_payload(self):
        with tempfile.TemporaryDirectory() as directory:
            package = Path(directory)
            asset = package / "index.js"
            asset.write_bytes(b"export {}")
            provenance = package / "provenance.json"
            receipt = {
                "schemaVersion": 2,
                "outputs": {asset.name: hashlib.sha256(asset.read_bytes()).hexdigest()},
            }
            data = json.dumps(receipt).encode()
            provenance.write_bytes(data)
            digest = hashlib.sha256(data).hexdigest()
            self.assertEqual(npm_package.verify_package(package, provenance_sha256=digest), digest)

            provenance.write_bytes(data + b"\n")
            with self.assertRaisesRegex(SystemExit, "package provenance differs"):
                npm_package.verify_package(package, provenance_sha256=digest)
            provenance.write_bytes(data)

            for path in (asset, package / "unlisted.js"):
                with self.subTest(path=path.name):
                    path.write_bytes(b"changed")
                    with self.assertRaisesRegex(SystemExit, "package bytes differ"):
                        npm_package.verify_package(package)
                    if path == asset:
                        path.write_bytes(b"export {}")
                    else:
                        path.unlink()

            receipt["schemaVersion"] = 1
            provenance.write_text(json.dumps(receipt))
            with self.assertRaisesRegex(SystemExit, "Unsupported browser SDK provenance format"):
                npm_package.verify_package(package)
