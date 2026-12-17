"""Check the Web producer's source inputs and toolchain selection."""

import shutil
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from sdk_tooling.cargo import runtime_notice_inputs
from sdk_tooling.runtime_notices import LIBRARY_NOTICE, RustCompiler

from distribution import npm_package


class WebPackageInputsTests(unittest.TestCase):
    def test_rust_sources_use_the_compiler_commit_across_sysroot_aliases(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            sysroot = root / "toolchain alias"
            source = sysroot / "lib/rustlib/src/rust"
            resolved_source = root / "installed toolchain/lib/rustlib/src/rust"
            commit = "a" * 40
            compiler = RustCompiler(
                banner="rustc 1.100.0 (aaaaaaaaa 2026-01-01)",
                version="1.100.0",
                revision=commit,
                sysroot=sysroot,
            )
            with patch.object(Path, "resolve", return_value=resolved_source):
                remaps = npm_package.rust_source_remaps(compiler)
            self.assertEqual(
                remaps,
                [
                    f"--remap-path-prefix={path}=/rustc/{commit}"
                    for path in (source, resolved_source)
                ],
            )
            with patch.object(Path, "resolve", return_value=source):
                self.assertEqual(
                    npm_package.rust_source_remaps(compiler),
                    [f"--remap-path-prefix={source}=/rustc/{commit}"],
                )

    def test_rust_compiler_banner_must_report_pinned_version(self):
        compiler = RustCompiler(
            banner="rustc 1.100.1 (aaaaaaaaa 2026-01-01)",
            version="1.100.0",
            revision="a" * 40,
            sysroot=Path.cwd(),
        )
        with self.assertRaisesRegex(SystemExit, "Use the Rust compiler pinned"):
            npm_package.rust_source_remaps(compiler)

    def test_portable_data_and_tooling_pin_change_the_source_inventory(self):
        checkout = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "source"
            checkout_inputs = npm_package.inputs(checkout)
            for name in checkout_inputs:
                if name.startswith(("@sdk-tooling/", f"{npm_package.RUST_NOTICES}/")):
                    continue
                target = source / name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(checkout / name, target)
            self.assertEqual(npm_package.inputs(source), checkout_inputs)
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
            verifier_lock = source / npm_package.VERIFIER_SOURCE / "Cargo.lock"
            with verifier_lock.open("ab") as lock:
                lock.write(b"\n# changed verifier dependency lock\n")
            verifier_updated = npm_package.inputs(source)
            self.assertEqual(
                {key for key in after if after[key] != verifier_updated[key]},
                {"distribution/web-package/Cargo.lock"},
            )
            manifest.write_text(f'[tooling]\nrevision = "{"b" * 40}"\n', encoding="utf-8")
            updated = npm_package.inputs(source)
            self.assertEqual(
                {key for key in updated if verifier_updated[key] != updated[key]}, {manifest.name}
            )

    def test_verified_package_requires_the_current_producer_sources(self):
        with (
            patch.object(npm_package, "package_data", return_value={"inputs": {}}),
            patch.object(npm_package, "inputs", return_value={"Cargo.lock": "changed"}),
            self.assertRaisesRegex(SystemExit, "SDK sources changed"),
        ):
            npm_package.verify_package(Path("package"), Path("source"), verifier=Path("verifier"))

    def test_compiler_notice_does_not_change_the_source_inventory(self):
        checkout = Path(__file__).resolve().parents[2]
        notices = runtime_notice_inputs(checkout) | {LIBRARY_NOTICE: b"installed library notice"}
        source_files = npm_package.source_file_hashes(checkout)
        inventory = source_files | npm_package.runtime_notice_hashes(notices)
        self.assertEqual(inventory, npm_package.inputs(checkout))


class WebCompiledDependenciesTests(unittest.TestCase):
    def setUp(self):
        workspace = {"id": "workspace", "manifest_path": "source/Cargo.toml", "source": None}
        registry_source = "registry+https://github.com/rust-lang/crates.io-index"
        registry_packages = [
            {
                "id": name,
                "name": name,
                "version": "1.0.0",
                "source": registry_source,
                "manifest_path": f"registry/src/bucket/{name}-1.0.0/Cargo.toml",
                "license": "MIT",
            }
            for name in (
                "target-library",
                "host-proc-macro",
                "host-build-script",
                "only-in-metadata",
            )
        ]
        self.metadata = {"packages": [workspace, *registry_packages]}
        self.artifacts = [
            {
                "package_id": package["id"],
                "manifest_path": package["manifest_path"],
                "target": {"kind": [kind]},
            }
            for package, kind in zip(
                self.metadata["packages"][:-1],
                ("cdylib", "lib", "proc-macro", "custom-build"),
                strict=True,
            )
        ]

    def test_selects_actual_registry_artifacts_including_host_compilation(self):
        artifacts = [*self.artifacts, self.artifacts[-1]]
        selected = npm_package.compiled_dependencies(self.metadata, artifacts)
        self.assertEqual(
            selected,
            [
                {key: value for key, value in package.items() if key != "id"}
                for package in self.metadata["packages"][1:-1]
            ],
        )

    def test_rejects_artifacts_without_matching_cargo_metadata(self):
        artifact = self.artifacts[-1]
        for update, diagnostic in [
            ({"package_id": "missing"}, "missing from Cargo metadata"),
            (
                {"manifest_path": "another-source/Cargo.toml"},
                "manifest differs from Cargo metadata",
            ),
        ]:
            with self.subTest(update=update), self.assertRaisesRegex(ValueError, diagnostic):
                npm_package.compiled_dependencies(self.metadata, [artifact | update])
