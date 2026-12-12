"""Exercise package-workspace selection and receipt timing without running .NET."""

import errno
import json
import shutil
import tempfile
import unittest
import zipfile
from contextlib import contextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from distribution import nuget, pack_nuget
from distribution.nuget import MACOS_RIDS, NuGetSDK, candidate_feed
from distribution.package_layout import KINDS


class PairedDistributionTests(unittest.TestCase):
    def test_only_the_rendering_build_uses_the_recognition_feed(self):
        root = Path(__file__).resolve().parents[2]
        feed = root / ".native-build/packages"
        recognition, rendering = (
            feed / f"NaviApps.PointerGestures.{kind.title()}.0.1.0.nupkg" for kind in KINDS
        )
        with (
            patch.object(pack_nuget.c_headers, "prepare_generated"),
            patch.object(pack_nuget, "xcframeworks", return_value={kind: kind for kind in KINDS}),
            patch.object(
                pack_nuget.nuget, "pack_native", side_effect=(recognition, rendering)
            ) as pack,
        ):
            self.assertEqual(
                pack_nuget.pack(pack_nuget.RUNTIMES, root=root), (rendering, recognition)
            )
        self.assertEqual(
            [(call.args[0], call.kwargs["sources"]) for call in pack.call_args_list],
            [("recognition", []), ("rendering", [feed])],
        )
        for call in pack.call_args_list:
            self.assertIn(root / "sdk-tooling.toml", call.kwargs["input_files"])
            self.assertIn(root / "distribution/package_layout.py", call.kwargs["input_files"])


class CandidateFeedTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.feed = self.root / "feed"
        self.feed.mkdir()
        self.version = "0.1.0-local.1"
        self.recognition, self.rendering = (
            self.feed / f"NaviApps.PointerGestures.{kind.title()}.{self.version}.nupkg"
            for kind in KINDS
        )

    def test_failed_second_build_keeps_feed_unchanged_and_allows_retry(self):
        previous = self.feed / "NaviApps.PointerGestures.Recognition.0.1.0-previous.nupkg"
        previous.write_bytes(b"previous")
        with self.assertRaisesRegex(ValueError, "rendering failed"):
            with candidate_feed(self.root, self.feed, self.version, KINDS) as stage:
                (stage / self.recognition.name).write_bytes(b"recognition")
                raise ValueError("rendering failed")
        self.assertEqual(list(self.feed.iterdir()), [previous])

        with candidate_feed(self.root, self.feed, self.version, KINDS) as stage:
            (stage / self.recognition.name).write_bytes(b"recognition")
            (stage / self.rendering.name).write_bytes(b"rendering")
            self.assertFalse(self.recognition.exists())
            self.assertFalse(self.rendering.exists())
        self.assertEqual(self.recognition.read_bytes(), b"recognition")
        self.assertEqual(self.rendering.read_bytes(), b"rendering")
        self.assertEqual(previous.read_bytes(), b"previous")

    def test_late_destination_collision_preserves_the_other_publishers_package(self):
        with self.assertRaises(FileExistsError):
            with candidate_feed(self.root, self.feed, self.version, KINDS) as stage:
                (stage / self.recognition.name).write_bytes(b"recognition")
                (stage / self.rendering.name).write_bytes(b"rendering")
                self.rendering.write_bytes(b"other publisher")
        self.assertEqual(list(self.feed.iterdir()), [self.rendering])
        self.assertEqual(self.rendering.read_bytes(), b"other publisher")

    def test_interrupt_after_linking_leaves_no_incomplete_candidate(self):
        link = Path.hardlink_to

        def interrupt(destination, staged):
            link(destination, staged)
            raise KeyboardInterrupt

        with patch.object(Path, "hardlink_to", interrupt), self.assertRaises(KeyboardInterrupt):
            with candidate_feed(self.root, self.feed, self.version, KINDS) as stage:
                (stage / self.recognition.name).write_bytes(b"recognition")
                (stage / self.rendering.name).write_bytes(b"rendering")
        self.assertEqual(list(self.feed.iterdir()), [])

    def test_package_binds_both_runtime_members_to_original_staged_bytes(self):
        sdk = NuGetSDK(self.root, "recognition", {}, "dotnet", None)
        library = self.root / "fixture.dylib"
        library.write_bytes(b"accepted library")
        replacement = b"changed during packing"

        def pack_project(*args, output, properties, **kwargs):
            package_inputs = Path(properties["NativePackageRoot"]) / sdk.layout.kind
            library.write_bytes(replacement)
            with zipfile.ZipFile(output / self.recognition.name, "w") as package:
                managed = f"lib/net10.0/{sdk.id}"
                package.writestr(managed + ".dll", b"assembly")
                package.writestr(
                    managed + ".xml",
                    f"<doc><assembly><name>{sdk.id}</name></assembly>"
                    "<members><member /></members></doc>",
                )
                for rid in MACOS_RIDS:
                    member = f"{rid}/native/{library.name}"
                    staged = package_inputs / member
                    staged.write_bytes(replacement)
                    package.write(staged, "runtimes/" + member)

        assets = dict.fromkeys(MACOS_RIDS, (library, library.name))
        with (
            patch.object(nuget, "packaged_files", return_value={}),
            patch("sdk_tooling.dotnet.pack_project", side_effect=pack_project),
            self.assertRaisesRegex(ValueError, "Packaged bytes differ from the accepted input"),
            candidate_feed(self.root, self.feed, self.version, ("recognition",)) as stage,
        ):
            sdk.stage_package(self.version, stage, assets)
        self.assertEqual(list(self.feed.iterdir()), [])

    def test_runtime_copy_fallback_preserves_the_snapshot_and_never_replaces_a_file(self):
        sdk = NuGetSDK(self.root, "recognition", {}, "dotnet", None)
        library = self.root / "fixture.dylib"
        original = b"accepted library"
        assets = dict.fromkeys(MACOS_RIDS, (library, library.name))

        for collision in (False, True):
            with self.subTest(collision=collision), tempfile.TemporaryDirectory() as directory:
                library.write_bytes(original)
                stage = Path(directory)
                inputs = stage / "package-inputs" / sdk.layout.kind
                first, second = (inputs / rid / "native" / library.name for rid in MACOS_RIDS)

                def unavailable(destination, source):
                    self.assertEqual((source, destination), (first, second))
                    library.write_bytes(b"changed original")
                    if collision:
                        destination.write_bytes(b"existing staging member")
                    raise OSError(errno.ENOTSUP, "hardlinks unavailable")

                def packed(*args, **kwargs):
                    self.assertEqual(first.read_bytes(), original)
                    self.assertEqual(second.read_bytes(), original)
                    self.assertFalse(first.samefile(second))
                    raise RuntimeError("Native sources staged")

                with (
                    patch.object(Path, "hardlink_to", unavailable),
                    patch("sdk_tooling.dotnet.pack_project", side_effect=packed) as pack_project,
                ):
                    if collision:
                        with self.assertRaises(FileExistsError):
                            sdk.stage_package(self.version, stage, assets)
                        self.assertEqual(second.read_bytes(), b"existing staging member")
                        pack_project.assert_not_called()
                    else:
                        with self.assertRaisesRegex(RuntimeError, "Native sources staged"):
                            sdk.stage_package(self.version, stage, assets)


class WindowsPackageWorkspaceTests(unittest.TestCase):
    version = "0.1.0-native.test"
    rid = "win-x64"
    library = "recognition_custom.dll"

    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        sdk = NuGetSDK(root, "recognition", {}, "dotnet", root / "reports")
        self.sdk = sdk
        (root / "global.json").write_text(
            '{"sdk":{"version":"10.0.403","rollForward":"disable"}}',
            encoding="utf-8",
        )
        self.feed = root / "feed"
        self.feed.mkdir()
        sdk.layout.nuget_consumer.parent.mkdir(parents=True)
        sdk.layout.nuget_consumer.write_text("fixture")
        sdk.layout.ffi.mkdir(parents=True)
        (sdk.layout.ffi / "Cargo.toml").write_text(
            '[package]\nname = "pointer-gesture-recognition-ffi"\n[lib]\nname = "recognition_custom"\n'
        )
        self.candidate = self.feed / f"{sdk.id}.{self.version}.nupkg"
        self.documentation = f"lib/net10.0/{sdk.id}.xml"
        with zipfile.ZipFile(self.candidate, "w") as package:
            package.writestr(self.documentation, b"fixture docs")
            package.writestr(f"runtimes/{self.rid}/native/{self.library}", b"fixture DLL")
        self.receipt = sdk.report_dir / f"package-check-{self.rid}.json"
        self.enterContext(patch("distribution.nuget.inspect_pe"))
        self.run_dotnet = self.enterContext(
            patch("distribution.nuget.subprocess.run", side_effect=self.dotnet_fixture)
        )

    def dotnet_fixture(self, argv, *, cwd, env, check):
        self.assertEqual(
            (cwd / "global.json").read_bytes(), (self.sdk.root / "global.json").read_bytes()
        )
        kind = argv[1]
        if kind == "restore":
            relative = f"{self.sdk.id.lower()}/{self.version}"
            installed = Path(env["NUGET_PACKAGES"]) / relative
            (installed / self.documentation).parent.mkdir(parents=True)
            shutil.copyfile(self.candidate, installed / self.candidate.name.lower())
            (installed / self.documentation).write_bytes(b"fixture docs")
            assets = cwd / "obj/project.assets.json"
            assets.parent.mkdir()
            assets.write_text(
                json.dumps(
                    {
                        "libraries": {
                            f"{self.sdk.id}/{self.version}": {
                                "path": relative,
                                "type": "package",
                            }
                        },
                    }
                )
            )
        elif kind == "build":
            output = cwd / "bin/Release/net10.0" / self.rid
            output.mkdir(parents=True)
            (output / self.library).write_bytes(b"fixture DLL")

    def consume(self, *, probe=None):
        self.sdk.package_consumer(self.rid, self.version, self.feed, execute=True, probe=probe)

    def test_receipt_waits_for_candidate_workspace_cleanup(self):
        calls = []

        @contextmanager
        def workspace(parent, *, prefix):
            with tempfile.TemporaryDirectory(dir=parent, prefix=prefix) as path:
                work = Path(path)
                calls.append(work)
                yield work
                self.assertFalse(self.receipt.exists())
                self.assertTrue((work / "native-loading" / self.library).is_file())

        def probe(work, output, env):
            native = work / "native-loading"
            native.mkdir()
            shutil.copyfile(output / self.library, native / self.library)
            return {"host-resolver": {"state": "loaded"}}

        with patch(
            "distribution.nuget.load",
            return_value=SimpleNamespace(temporary_workspace=workspace),
        ):
            self.consume(probe=probe)
        self.assertEqual(len(calls), 1)
        self.assertFalse(calls[0].exists())
        report = json.loads(self.receipt.read_text())
        self.assertEqual(report["result"], "passed")
        self.assertEqual(report["nativeLoading"], {"host-resolver": {"state": "loaded"}})

    def test_workspace_cleanup_failure_blocks_receipt(self):
        failure = PermissionError("A native loading fixture could not be removed")

        @contextmanager
        def workspace(parent, *, prefix):
            with tempfile.TemporaryDirectory(dir=parent, prefix=prefix) as path:
                yield Path(path)
                raise failure

        with (
            patch(
                "distribution.nuget.load",
                return_value=SimpleNamespace(temporary_workspace=workspace),
            ),
            self.assertRaises(PermissionError) as ctx,
        ):
            self.consume()
        self.assertIs(ctx.exception, failure)
        self.assertFalse(self.receipt.exists())

    def test_restore_cannot_accept_a_temporarily_replaced_primary_package(self):
        original = self.candidate.read_bytes()

        def replace_during_restore(argv, **options):
            if argv[1] == "restore":
                self.candidate.write_bytes(original + b"changed archive")
            self.dotnet_fixture(argv, **options)
            if argv[1].endswith("Consumer.dll"):
                self.candidate.write_bytes(original)

        self.run_dotnet.side_effect = replace_during_restore
        with self.assertRaisesRegex(
            ValueError, "Installed package differs from the local candidate"
        ):
            self.consume()
        self.assertEqual(
            [call.args[0][1] for call in self.run_dotnet.call_args_list], ["restore", "build"]
        )
        self.assertFalse(self.receipt.exists())
