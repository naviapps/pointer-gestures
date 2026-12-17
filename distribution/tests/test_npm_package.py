"""Check the Web producer's source inputs and toolchain selection."""

import hashlib
import io
import shutil
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from sdk_tooling.cargo import runtime_notice_inputs
from sdk_tooling.registry_sources import lock_index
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


class WebRegistryNoticeTests(unittest.TestCase):
    def setUp(self):
        temporary = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(temporary).resolve()
        self.destination = self.root / "notices"
        self.destination.mkdir()

    def fixture(self, notices, *, license_file=""):
        name = "browser-fixture"
        version = "1.0.0"
        label = f"{name}-{version}"
        source = "registry+https://github.com/rust-lang/crates.io-index"
        crate = self.root / "registry/src/registry-index" / label
        archive = self.root / "registry/cache/registry-index" / f"{label}.crate"
        archive.parent.mkdir(parents=True)
        cargo = f'[package]\nname = "{name}"\nversion = "{version}"\nlicense = "MIT"\n'
        if license_file:
            cargo += f'license-file = "{license_file}"\n'
        files = {"Cargo.toml": cargo.encode(), **notices}
        with tarfile.open(archive, "w:gz") as package_archive:
            for relative, data in files.items():
                expanded = crate / relative
                expanded.parent.mkdir(parents=True, exist_ok=True)
                expanded.write_bytes(data)
                entry = tarfile.TarInfo(f"{label}/{relative}")
                entry.size = len(data)
                package_archive.addfile(entry, io.BytesIO(data))
        locked = {"name": name, "version": version, "source": source}
        dependency = locked | {
            "id": "compiled-registry-package",
            "license": "MIT",
            "manifest_path": str(crate / "Cargo.toml"),
        }
        metadata = {"packages": [{"id": "workspace", "source": None}, dependency, {"id": "unused"}]}
        locked["checksum"] = hashlib.sha256(archive.read_bytes()).hexdigest()
        lock_file = "[[package]]\n" + "".join(
            f'{key} = "{value}"\n' for key, value in locked.items()
        )
        return metadata, {"workspace", dependency["id"]}, lock_file.encode(), crate, label

    def test_publishes_exact_notices_only_for_compiled_packages(self):
        originals = {"LICENSE": b"original license\r\n", "legal/original.txt": b"original text\n"}
        metadata, compiled, locked, _, label = self.fixture(
            originals | {"samples/NOTICE": b"unselected nested notice"},
            license_file="legal/original.txt",
        )
        dependencies = npm_package.stage_registry_notices(
            metadata, compiled, lock_index(locked), self.destination
        )
        self.assertEqual(
            dependencies, {label: {"source": metadata["packages"][1]["source"], "license": "MIT"}}
        )
        staged = self.destination / label
        self.assertEqual(
            {
                path.relative_to(staged).as_posix(): path.read_bytes()
                for path in staged.rglob("*")
                if path.is_file()
            },
            originals,
        )

    def test_refuses_modified_expanded_sources(self):
        metadata, compiled, locked, crate, _ = self.fixture({"LICENSE": b"original"})
        (crate / "LICENSE").write_bytes(b"modified")
        with self.assertRaisesRegex(
            ValueError, "Registry source differs from its verified locked archive"
        ):
            npm_package.stage_registry_notices(
                metadata, compiled, lock_index(locked), self.destination
            )
        self.assertFalse(list(self.destination.iterdir()))

    def test_refuses_unverified_locks_and_missing_notices(self):
        metadata, compiled, locked, _, _ = self.fixture({})
        for invalid in (b"", locked * 2):
            with self.assertRaisesRegex(RuntimeError, "no exact Cargo.lock identity"):
                npm_package.stage_registry_notices(
                    metadata, compiled, lock_index(invalid), self.destination
                )
        no_checksum = locked.split(b"checksum = ", 1)[0]
        with self.assertRaisesRegex(ValueError, "Missing locked checksum"):
            npm_package.stage_registry_notices(
                metadata, compiled, lock_index(no_checksum), self.destination
            )
        with self.assertRaisesRegex(ValueError, "Missing upstream license notices"):
            npm_package.stage_registry_notices(
                metadata, compiled, lock_index(locked), self.destination
            )
        self.assertFalse(list(self.destination.iterdir()))
