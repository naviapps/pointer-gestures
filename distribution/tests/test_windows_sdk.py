"""Exercise the SDK's Windows toolchain routing, export and import policies."""

import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from sdk_tooling.adapters import support_inputs

from distribution import nuget, windows_sdk


class PointerNativeInputTests(unittest.TestCase):
    def test_packaging_changes_preserve_native_input_identity(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        distribution = root / "distribution"
        distribution.mkdir()
        native_drivers = ("windows_sdk.py", "package_layout.py", "verify_native_host.py")
        for filename in (*native_drivers, "pack_nuget.py"):
            (distribution / filename).write_text(filename, encoding="utf-8")

        product = SimpleNamespace(
            package="ffi", library="ffi", build_sources=lambda: {"Cargo.lock": "locked"}
        )
        with patch.object(windows_sdk, "ffi_product", return_value=product):
            sdk = windows_sdk.WindowsSDK(root)

        native_inputs = sdk.sources()
        acceptance_before = support_inputs(root)["distribution/pack_nuget.py"]
        (distribution / "pack_nuget.py").write_text("packaging change", encoding="utf-8")
        self.assertEqual(sdk.sources(), native_inputs)
        self.assertNotEqual(support_inputs(root)["distribution/pack_nuget.py"], acceptance_before)
        self.assertEqual(native_inputs["Cargo.lock"], "locked")

        for filename in native_drivers:
            with self.subTest(filename=filename):
                driver = distribution / filename
                before = sdk.sources()
                driver.write_text("native driver change", encoding="utf-8")
                self.assertNotEqual(sdk.sources(), before)


class PointerExportPolicyTests(unittest.TestCase):
    def test_each_library_requires_its_portable_and_windows_header_exports(self):
        for kind in ("recognition", "rendering"):
            with self.subTest(kind=kind), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                include = root / "crates" / (kind + "-ffi") / "include"
                platform = include / "windows"
                platform.mkdir(parents=True)
                prefix = f"pointer_gesture_{kind}_"
                (include / "portable.h").write_text(
                    f"uint32_t {prefix}abi_version(void);\nvoid unrelated_function(void);\n"
                )
                (platform / "native.h").write_text(f"uint32_t {prefix}windows_abi_version(void);\n")
                with patch.object(
                    windows_sdk,
                    "ffi_product",
                    return_value=SimpleNamespace(package="ffi", library="ffi"),
                ):
                    sdk = windows_sdk.WindowsSDK(root, kind)
                self.assertEqual(
                    sdk.symbols, {prefix + "abi_version", prefix + "windows_abi_version"}
                )


class PointerDLLPolicyTests(unittest.TestCase):
    def accepted(self, name):
        def inspector(path, machine, symbols, *, allow_import):
            if not allow_import(name):
                raise ValueError("Unexpected runtime dependency: " + name)
            return {"imports": [name]}

        with patch.object(windows_sdk, "load", return_value=SimpleNamespace(inspect_pe=inspector)):
            return windows_sdk.inspect_pe(
                Path("owned.dll"), windows_sdk.MACHINE, {"pointer_gesture_recognition_test"}
            )

    def test_system_rng_and_windows_api_sets_remain_allowed(self):
        for name in (
            "kernel32.dll",
            "gdi32.dll",
            "bcryptprimitives.dll",
            "api-ms-win-core-file-l1-1-0.dll",
        ):
            self.assertEqual(self.accepted(name)["imports"], [name])

    def test_external_crt_or_similarly_named_dll_is_not_allowed(self):
        for name in (
            "vcruntime140.dll",
            "surprise.dll",
            "bcryptprimitives-extra.dll",
            "api-ms-win-crt-heap-l1-1-0.dll",
        ):
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.accepted(name)


class WindowsTargetSelectionTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (self.root / "global.json").write_text(
            '{"sdk":{"version":"10.0.403","rollForward":"disable"}}'
        )
        self.enterContext(
            patch.object(
                windows_sdk,
                "ffi_product",
                return_value=SimpleNamespace(package="ffi", library="ffi"),
            )
        )
        self.sdk = windows_sdk.WindowsSDK(self.root)

    def test_native_checks_require_windows(self):
        with (
            patch.object(windows_sdk.sys, "platform", "darwin"),
            patch.object(windows_sdk, "load") as load,
        ):
            with self.assertRaisesRegex(ValueError, "requires a Windows worker"):
                windows_sdk.prepare_windows(self.root)
            load.assert_not_called()

    def test_arm64_host_prepares_only_x64_build_and_runtime_consumers(self):
        compiler = self.root / "msvc"
        dotnet = str(self.root / "dotnet-x64" / "dotnet.exe")
        shared = Mock()
        shared.host_architecture.return_value = "arm64"
        shared.native_msvc_environment.side_effect = lambda host, env, **_: (env, compiler)
        shared.native_environment.side_effect = lambda host, env, **_: (env, compiler, dotnet)
        shared.target_dotnet.return_value = dotnet
        check_output = Mock(return_value="10.0.403\n")
        with (
            patch.object(windows_sdk.sys, "platform", "win32"),
            patch.object(windows_sdk.sys, "argv", ["windows_sdk", "build"]),
            patch.dict(windows_sdk.os.environ, {"DOTNET_BIN": dotnet}),
            patch.object(windows_sdk, "__file__", str(self.root / "distribution/windows_sdk.py")),
            patch.object(windows_sdk, "load", return_value=shared),
            patch.object(windows_sdk.subprocess, "check_output", check_output),
            patch.object(windows_sdk.c_headers, "prepare_generated"),
        ):
            windows_sdk.main()
            shared.native_msvc_environment.assert_called_once()
            call = shared.native_msvc_environment.call_args
            self.assertEqual(call.args[0], "arm64")
            self.assertEqual(call.kwargs, {"target_architecture": "x64"})
            self.assertEqual(shared.build_library.call_count, 2)
            for kind, call in zip(
                windows_sdk.KINDS, shared.build_library.call_args_list, strict=True
            ):
                build = call.kwargs
                self.assertEqual(build["output_root"].name, kind)
                self.assertEqual(
                    (build["architecture"], build["native_host"], build["tools"]),
                    ("x64", "arm64", compiler),
                )
            shared.target_dotnet.assert_not_called()
            shared.native_environment.assert_not_called()
            check_output.assert_not_called()
            _, host, tools, selected = windows_sdk.prepare_windows(self.root, msvc=True)
            self.assertEqual((host, tools, selected), ("arm64", compiler, dotnet))
            self.assertEqual(
                shared.native_environment.call_args.kwargs, {"target_architecture": "x64"}
            )
            _, host, tools, selected = windows_sdk.prepare_windows(self.root)
            self.assertEqual((host, tools, selected), ("arm64", None, dotnet))
            self.assertEqual(shared.target_dotnet.call_args.args[:2], ("arm64", "x64"))
            check_output.return_value = "10.0.402\n"
            with self.assertRaisesRegex(ValueError, "pinned x64 .NET SDK"):
                windows_sdk.prepare_windows(self.root)

    def test_cli_rejects_an_arm64_runtime(self):
        with (
            patch.object(
                windows_sdk.sys,
                "argv",
                ["nuget", "pack", "--rid", "win-arm64", "--version", "0.1.0-preview"],
            ),
            patch.object(windows_sdk, "load") as load,
            patch("sys.stderr"),
        ):
            with self.assertRaises(SystemExit) as exit:
                nuget.main()
            self.assertEqual(exit.exception.code, 2)
            load.assert_not_called()

    def test_cli_packs_only_the_selected_windows_candidate(self):
        dotnet = str(self.root / "dotnet-x64" / "dotnet.exe")
        feed = self.root / "feed"
        version = "0.1.0-preview"
        name = f"NaviApps.PointerGestures.Rendering.{version}.nupkg"
        runtime = self.root.resolve() / ".native-build/windows/rendering" / windows_sdk.RID

        def stage(sdk, selected_version, directory, assets):
            self.assertEqual(sdk.dotnet, dotnet)
            self.assertEqual(selected_version, version)
            self.assertEqual(assets, {windows_sdk.RID: (runtime / "ffi.dll", "ffi.dll")})
            (directory / name).write_bytes(b"checked package")

        args = [
            "nuget",
            "pack",
            "--sdk",
            "rendering",
            "--rid",
            "win-x64",
            "--version",
            version,
            "--output",
            str(feed),
        ]
        with (
            patch.object(windows_sdk.sys, "argv", args),
            patch.dict(windows_sdk.os.environ, {"DOTNET_BIN": dotnet}, clear=True),
            patch.object(nuget, "__file__", str(self.root / "distribution/nuget.py")),
            patch.object(windows_sdk.c_headers, "prepare_generated") as prepare,
            patch.object(windows_sdk.WindowsSDK, "verify", return_value=runtime),
            patch.object(nuget.NuGetSDK, "stage_package", autospec=True, side_effect=stage),
            patch("builtins.print"),
        ):
            nuget.main()
        prepare.assert_called_once()
        self.assertEqual(prepare.call_args.args, (self.root.resolve(),))
        self.assertEqual(prepare.call_args.kwargs["product"], "rendering")
        self.assertEqual(list(feed.iterdir()), [feed / name])
        self.assertEqual((feed / name).read_bytes(), b"checked package")

    def test_standalone_package_check_prepares_native_exports_before_restore(self):
        version = "0.1.0-preview"
        feed = self.root / "feed"
        for command, kind, product, host in (
            ("check-package", "recognition", "recognition", None),
            ("test-package", "rendering", None, "arm64"),
        ):
            with self.subTest(command=command, kind=kind):
                args = [
                    "nuget",
                    command,
                    "--sdk",
                    kind,
                    "--rid",
                    "win-x64",
                    "--version",
                    version,
                    "--feed",
                    str(feed),
                ]

                def consume(sdk, rid, selected_version, selected_feed, *, execute, probe, evidence):
                    self.assertEqual(
                        (sdk.layout.kind, rid, selected_version, selected_feed),
                        (kind, windows_sdk.RID, version, feed),
                    )
                    self.assertEqual(execute, host is not None)
                    self.assertEqual(probe is not None, execute)
                    self.assertEqual(
                        evidence, windows_sdk.WindowsSDK.execution(host) if host else None
                    )
                    if execute:
                        self.assertEqual(sdk.dotnet, "owned-x64-dotnet")
                    prepare.assert_called_once()
                    self.assertEqual(prepare.call_args.args, (self.root.resolve(),))
                    self.assertEqual(prepare.call_args.kwargs["product"], product)

                with (
                    patch.object(windows_sdk.sys, "argv", args),
                    patch.dict(windows_sdk.os.environ, {"PATH": "owned-tools"}, clear=True),
                    patch.object(nuget, "__file__", str(self.root / "distribution/nuget.py")),
                    patch.object(
                        nuget,
                        "prepare_windows",
                        return_value=({}, host, None, "owned-x64-dotnet"),
                    ) as provision,
                    patch.object(windows_sdk.c_headers, "prepare_generated") as prepare,
                    patch.object(
                        nuget.NuGetSDK,
                        "package_consumer",
                        autospec=True,
                        side_effect=consume,
                    ) as check,
                ):
                    nuget.main()
                check.assert_called_once()
                self.assertEqual(provision.call_count, int(host is not None))

    def test_native_execution_requires_the_same_dll_that_was_staged(self):
        directory = self.sdk.native / windows_sdk.RID
        directory.mkdir(parents=True)
        library = directory / "ffi.dll"
        library.write_bytes(b"verified native build")
        (directory / "native-build.json").write_text("{}")
        caller = self.sdk.ffi / "tests/c/ownership.c"
        caller.parent.mkdir(parents=True)
        caller.touch()
        work = self.sdk.native / ("test-" + windows_sdk.RID)
        staged = work / library.name
        tools = self.root / "msvc tools"
        shared = Mock()
        original_load = windows_sdk.load

        def load(name):
            return shared if name == "windows" else original_load(name)

        def run(argv, *, cwd, env, check):
            self.assertTrue(check)
            if argv[0] == str(tools / "cl.exe"):
                self.assertEqual(cwd, self.root.resolve())
                self.assertIn("/std:c11", argv)
                self.assertIn(str(directory / "ffi.dll.lib"), argv)
            else:
                self.assertEqual((argv, cwd), ([str(work / "ownership.exe")], work))
                self.assertEqual(staged.read_bytes(), b"verified native build")
                for path in (library, staged):
                    path.write_bytes(b"different but matching")

        with (
            patch.object(windows_sdk, "load", side_effect=load),
            patch.object(windows_sdk, "report_layout"),
            patch.object(windows_sdk.subprocess, "run", side_effect=run),
            patch.object(self.sdk, "verify", return_value=directory),
            patch.object(self.sdk, "rust", return_value="host: " + windows_sdk.TARGET),
            patch.object(self.sdk, "run") as test_rust,
            self.assertRaisesRegex(ValueError, "tested DLL differs"),
        ):
            self.sdk.test_native("x64", tools)
        test_rust.assert_not_called()
        self.assertFalse((work / "result.json").exists())

    def test_input_probes_can_reuse_managed_output_from_native_host_check(self):
        self.sdk.package = "pointer-gesture-recognition-ffi"
        directory = self.sdk.native / windows_sdk.RID
        directory.mkdir(parents=True)
        library = directory / "ffi.dll"
        library.write_bytes(b"verified native build")
        assembly = self.root / "managed" / "checked.dll"
        assembly.parent.mkdir()
        assembly.write_bytes(b"checked test assembly")
        shared = Mock()
        program = (
            self.sdk.native / "target" / windows_sdk.TARGET / "release/examples/desktop_probe.exe"
        )
        with (
            patch.object(windows_sdk, "load", return_value=shared),
            patch.object(self.sdk, "verify", return_value=directory),
            patch.object(self.sdk, "rust", return_value="host: " + windows_sdk.TARGET),
            patch.object(self.sdk, "run") as run,
        ):
            self.sdk.test_input("x64", managed_assembly=assembly)
            shared.build_managed.assert_not_called()
            shared.require_pe_machine.assert_called_once_with(program, "x64")
            self.assertEqual(run.call_args_list[-2].args, ([program],))
            run.assert_called_with([self.sdk.dotnet, assembly, "--windows-input"])
            self.assertEqual(assembly.read_bytes(), b"checked test assembly")
            self.assertEqual((assembly.parent / library.name).read_bytes(), library.read_bytes())

            standalone = windows_sdk.release_assembly(self.sdk.layout.tests)
            standalone.parent.mkdir(parents=True)
            self.sdk.test_input("x64")
            shared.build_managed.assert_called_once_with(
                self.sdk.dotnet,
                self.sdk.layout.tests,
                cwd=self.sdk.root,
                env=self.sdk.env,
                properties={"UseSharedCompilation": "false"},
                verify_style=True,
            )
            run.assert_called_with([self.sdk.dotnet, standalone, "--windows-input"])


if __name__ == "__main__":
    unittest.main()
