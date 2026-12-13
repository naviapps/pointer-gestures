"""Exercise the SDK's Windows toolchain routing, export and import policies."""

import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from sdk_tooling import windows
from sdk_tooling.adapters import support_inputs
from sdk_tooling.artifacts import file_sha256, hashes

from distribution import verify_native_host, windows_sdk


class PointerNativeInputTests(unittest.TestCase):
    def test_unrelated_consumer_tools_preserve_native_input_identity(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        distribution = root / "distribution"
        distribution.mkdir()
        native_drivers = ("windows_sdk.py", "verify_native_host.py")
        for filename in (*native_drivers, "c_consumer.py"):
            (distribution / filename).write_text(filename, encoding="utf-8")

        product = SimpleNamespace(
            package="ffi",
            library="ffi",
            ffi=root / "crates/recognition-ffi",
            build_sources=lambda: {"Cargo.lock": "locked"},
        )
        with patch.object(windows_sdk, "ffi_product", return_value=product):
            sdk = windows_sdk.WindowsSDK(root)

        native_inputs = sdk.sources()
        acceptance_before = support_inputs(root)["distribution/c_consumer.py"]
        (distribution / "c_consumer.py").write_text("consumer fixture change", encoding="utf-8")
        self.assertEqual(sdk.sources(), native_inputs)
        self.assertNotEqual(support_inputs(root)["distribution/c_consumer.py"], acceptance_before)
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
                    return_value=SimpleNamespace(package="ffi", library="ffi", ffi=include.parent),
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
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(
            patch.object(
                windows_sdk,
                "ffi_product",
                return_value=SimpleNamespace(package="ffi", library="ffi", ffi=self.root / "ffi"),
            )
        )
        self.sdk = windows_sdk.WindowsSDK(self.root)

    def test_native_checks_require_windows(self):
        with (
            patch.object(windows_sdk.sys, "platform", "darwin"),
            patch.object(windows_sdk, "load") as load,
        ):
            with self.assertRaisesRegex(ValueError, "requires a Windows worker"):
                windows_sdk.prepare_windows()
            load.assert_not_called()

    def test_arm64_host_prepares_only_x64_build_and_runtime_consumers(self):
        compiler = self.root / "msvc"
        shared = Mock()
        shared.host_architecture.return_value = "arm64"
        shared.native_msvc_environment.side_effect = lambda host, env, **_: (env, compiler)
        with (
            patch.object(windows_sdk.sys, "platform", "win32"),
            patch.object(windows_sdk.sys, "argv", ["windows_sdk", "build"]),
            patch.object(windows_sdk, "__file__", str(self.root / "distribution/windows_sdk.py")),
            patch.object(windows_sdk, "load", return_value=shared),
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

    def test_native_c_callers_use_the_published_candidate_and_check_its_exact_bytes(self):
        sources = (
            self.sdk.ffi / "tests/c/layout.c",
            self.sdk.ffi / "tests/c/ownership.c",
            self.root / "fixtures/consumers/c/recognition.c",
        )
        for source in sources:
            source.parent.mkdir(parents=True, exist_ok=True)
            source.write_bytes(b"C fixture")
        built = self.sdk.native / windows_sdk.RID
        work = self.sdk.native / ("test-" + windows_sdk.RID)
        tools = self.root / "msvc tools"
        outputs = {
            built / "ffi.dll": b"verified native build",
            built / "ffi.dll.lib": b"verified import library",
            built / "include/ffi.h": b"verified published header",
            built / "licenses/example-1.0.0/LICENSE": b"verified published license",
        }
        receipt_path = built / "native-build.json"
        for changed in (
            "ffi.dll",
            "ffi.dll.lib",
            "include/ffi.h",
            "licenses/example-1.0.0/LICENSE",
            "native-build.json",
            None,
        ):
            with self.subTest(changed=changed):
                for path, data in outputs.items():
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(data)
                receipt = {"outputs": hashes(outputs, built)}
                receipt_path.write_text(json.dumps(receipt))
                compiled = []
                executed = []
                rust = []

                def run(argv, *, cwd, env, check):
                    self.assertTrue(check)
                    if argv[0] == str(tools / "cl.exe"):
                        index = len(compiled)
                        self.assertIn("/std:c11", argv)
                        self.assertIn(str(sources[index]), argv)
                        self.assertIn("/I" + str(built / "include"), argv)
                        self.assertIn(str(cwd.parent / "ffi.dll.lib"), argv)
                        self.assertEqual(cwd.name, f"c-{index + 1}")
                        compiled.append(cwd)
                    elif argv[0] == "cargo":
                        self.assertEqual(cwd, self.root)
                        rust.append(argv)
                    else:
                        self.assertEqual(cwd, compiled[len(executed)])
                        dll = cwd.parent / "ffi.dll"
                        self.assertEqual(dll.read_bytes(), outputs[built / "ffi.dll"])
                        self.assertEqual(Path(argv[0]).parent, dll.parent)
                        executed.append(argv)
                        if changed:
                            (built / changed).write_bytes(b"mutated published file")
                            if changed == "ffi.dll":
                                dll.write_bytes(b"mutated published file")

                with (
                    patch.object(windows, "require_pe_machine"),
                    patch.object(windows_sdk.subprocess, "run", side_effect=run),
                    patch.object(self.sdk, "verify", return_value=(built, receipt)),
                    patch.object(self.sdk, "rust", return_value="host: " + windows_sdk.TARGET),
                ):
                    if changed:
                        with self.assertRaisesRegex(ValueError, "differ from the verified build"):
                            self.sdk.test_native("x64", tools)
                        self.assertEqual((len(compiled), len(executed), len(rust)), (1, 1, 0))
                        self.assertFalse((work / "result.json").exists())
                    else:
                        self.sdk.test_native("x64", tools)
                        self.assertEqual((len(compiled), len(executed), len(rust)), (3, 3, 1))
                        self.assertEqual(
                            rust[0][2:-4],
                            [
                                "-p",
                                "pointer-gesture-recognition",
                                "-p",
                                "ffi",
                                "-p",
                                "pointer-gesture-recognition-windows",
                            ],
                        )
                        result = json.loads((work / "result.json").read_bytes())
                        self.assertEqual(result["nativeReceipt"], file_sha256(receipt_path))
                        self.assertEqual(result["executionMode"], "native")
                        self.assertEqual(result["result"], "passed")
                self.assertFalse(list(self.sdk.native.glob("c-fixtures-*")))

    def test_windows_build_stages_original_notice_bytes_in_the_distribution_layout(self):
        include = self.sdk.ffi / "include/public.h"
        include.parent.mkdir(parents=True)
        include.write_bytes(b"uint32_t pointer_gesture_recognition_abi_version(void);")
        stage = self.root / "stage"
        stage.mkdir()
        notices = {
            "LICENSE": b"SDK LICENSE\r\n",
            "ThirdParty/Rust/provenance.json": b'{"version": "test"}\n',
            "ThirdParty/registry-notices.json": b"generated inventory\n",
            "ThirdParty/registry-upstream-notices.json": b"manual inventory\r\n",
            "ThirdParty/example-1.0.0/docs/LICENSE": b"registry original\r\n",
        }
        shared = Mock()
        shared.build_library.side_effect = lambda *args, stage_extra, **kwargs: stage_extra(
            stage, notices
        )
        with patch.object(windows_sdk, "load", return_value=shared):
            self.sdk.build("x64", self.root)
        self.assertEqual(
            {
                p.relative_to(stage).as_posix(): p.read_bytes()
                for p in stage.rglob("*")
                if p.is_file()
            },
            {
                "include/public.h": include.read_bytes(),
                "licenses/LICENSE": notices["LICENSE"],
                "licenses/Rust/provenance.json": notices["ThirdParty/Rust/provenance.json"],
                "licenses/registry-upstream-notices.json": notices[
                    "ThirdParty/registry-upstream-notices.json"
                ],
                "licenses/example-1.0.0/docs/LICENSE": notices[
                    "ThirdParty/example-1.0.0/docs/LICENSE"
                ],
            },
        )

    def test_desktop_probes_select_the_native_rust_examples(self):
        for kind, example, arguments in (
            ("recognition", "desktop_probe", []),
            ("rendering", "desktop_overlay_probe", ["--owned-desktop"]),
        ):
            with self.subTest(kind=kind):
                sdk = windows_sdk.WindowsSDK(self.root, kind)
                target = sdk.native / "target"
                program = target / windows_sdk.TARGET / "release/examples" / (example + ".exe")
                shared = Mock()
                with (
                    patch.object(windows_sdk, "load", return_value=shared),
                    patch.object(sdk, "verify"),
                    patch.object(sdk, "rust", return_value="host: " + windows_sdk.TARGET),
                    patch.object(sdk, "run") as run,
                ):
                    sdk.test_desktop("x64")
                shared.require_pe_machine.assert_called_once_with(program, "x64")
                build, probe = run.call_args_list
                self.assertIn(f"pointer-gesture-{kind}-windows", build.args[0])
                self.assertIn(example, build.args[0])
                self.assertEqual(probe.args, ([program, *arguments],))

    def test_host_gate_runs_desktop_probes_only_on_explicit_opt_in(self):
        for opt_in in (False, True):
            with self.subTest(opt_in=opt_in):
                sdks = (Mock(), Mock())
                arguments = ["verify_native_host.py", *(["--desktop-input"] if opt_in else [])]
                with (
                    patch.object(verify_native_host, "ROOT", self.root),
                    patch.object(windows_sdk.sys, "argv", arguments),
                    patch.object(
                        verify_native_host, "acceptance_source", return_value=("commit", None)
                    ),
                    patch.object(verify_native_host, "support_inputs", return_value={}),
                    patch.object(
                        verify_native_host, "prepare_windows", return_value=({}, "x64", self.root)
                    ),
                    patch.object(verify_native_host.subprocess, "run"),
                    patch.object(windows_sdk.c_headers, "prepare_generated"),
                    patch.object(verify_native_host, "WindowsSDK", side_effect=sdks),
                ):
                    verify_native_host.main()
                for sdk in sdks:
                    sdk.build.assert_called_once_with("x64", self.root)
                    sdk.test_native.assert_called_once_with("x64", self.root)
                    self.assertEqual(sdk.test_desktop.call_count, int(opt_in))


if __name__ == "__main__":
    unittest.main()
