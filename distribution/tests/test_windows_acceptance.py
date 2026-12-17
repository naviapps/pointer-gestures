"""Exercise Pointer Gestures' Windows delivery policy."""

import contextlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

from sdk_tooling import windows
from sdk_tooling.artifacts import file_sha256
from sdk_tooling.ffi import FfiProduct

from distribution import verify_native_host as host


class WindowsAcceptanceTests(unittest.TestCase):
    def test_headless_acceptance_delivers_recognition_c(self):
        prepared_inputs = {"Cargo.lock": "prepared-lock-sha256"}
        self.enterContext(patch.object(FfiProduct, "build_sources", return_value=prepared_inputs))
        driver = "distribution/verify_native_host.py"
        with (
            patch.object(host, "accept_x64_batch", return_value="arm64") as accept,
            contextlib.redirect_stdout(io.StringIO()) as output,
        ):
            host.main([])
        root, (product,) = accept.call_args.args
        accept.assert_called_once()
        self.assertEqual(root, host.ROOT)
        self.assertEqual(product.product, "recognition")
        self.assertEqual(product.c_fixture, "crates/recognition-ffi/tests/c/layout.c")
        self.assertEqual(
            product.additional_c_fixtures,
            ("crates/recognition-ffi/tests/c/ownership.c", "fixtures/consumers/c/recognition.c"),
        )
        self.assertEqual(product.c_standard, "c11")
        self.assertEqual(product.receipt_name, "pointer-gestures-recognition-windows.json")
        self.assertIs(product.allow_import, host.system_import)
        self.assertIsNone(product.sdk_fixture)
        self.assertEqual(
            product.source_inputs(), prepared_inputs | {driver: file_sha256(root / driver)}
        )
        self.assertIn("Pointer Gestures acceptance passed on arm64.", output.getvalue())

    def test_desktop_probes_are_rejected_on_hosted_actions(self):
        with (
            patch.dict(os.environ, GITHUB_ACTIONS="true"),
            patch.object(host, "accept_x64_batch") as accept,
            contextlib.redirect_stderr(io.StringIO()),
            self.assertRaises(SystemExit) as error,
        ):
            host.main(["--desktop-input"])
        self.assertEqual(error.exception.code, 2)
        accept.assert_not_called()

    def test_desktop_opt_in_runs_both_rust_probes(self):
        with (
            patch.dict(os.environ, GITHUB_ACTIONS="false"),
            patch.object(host, "accept_x64_batch", return_value="x64") as accept,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            host.main(["--desktop-input"])
        _, (product,) = accept.call_args.args
        self.assertEqual(product.product, "recognition")
        candidate = Path("candidate")
        target = candidate / "target"
        examples = target / host.TARGET / "release/examples"
        input_probe = examples / "desktop_probe.exe"
        overlay_probe = examples / "desktop_overlay_probe.exe"
        run = Mock()
        with patch.object(windows, "require_pe_machine") as machine:
            receipt = product.sdk_fixture(candidate, run)
        self.assertEqual(receipt, {"desktopProbes": ["desktop_probe", "desktop_overlay_probe"]})
        self.assertEqual(
            machine.call_args_list, [call(input_probe, "x64"), call(overlay_probe, "x64")]
        )
        build_flags = (
            "--release",
            "--locked",
            "--offline",
            "--target",
            host.TARGET,
            "--target-dir",
            target,
        )
        self.assertEqual(
            run.call_args_list,
            [
                call(
                    "cargo",
                    "build",
                    "--package",
                    "pointer-gesture-recognition-windows",
                    "--example",
                    "desktop_probe",
                    *build_flags,
                ),
                call(input_probe),
                call(
                    "cargo",
                    "build",
                    "--package",
                    "pointer-gesture-rendering-windows",
                    "--example",
                    "desktop_overlay_probe",
                    *build_flags,
                ),
                call(overlay_probe, "--owned-desktop"),
            ],
        )

    def test_only_known_system_dlls_and_non_crt_api_sets_are_allowed(self):
        for name in (
            "bcryptprimitives.dll",
            "gdi32.dll",
            "api-ms-win-core-file-l1-1-0.dll",
            "ext-ms-win-ntuser-window-l1-1-0.dll",
        ):
            with self.subTest(name=name):
                self.assertTrue(host.system_import(name))
        for name in (
            "vcruntime140.dll",
            "ucrtbase.dll",
            "bcryptprimitives-extra.dll",
            "api-ms-win-crt-heap-l1-1-0.dll",
        ):
            with self.subTest(name=name):
                self.assertFalse(host.system_import(name))

    def test_package_includes_abi_headers_and_preserves_original_notice_bytes(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        ffi = root / "ffi"
        portable_header = ffi / "include/sdk.h"
        windows_header = ffi / "include/windows/sdk_windows.h"
        windows_header.parent.mkdir(parents=True)
        portable_header.write_bytes(b"// portable\n")
        windows_header.write_bytes(b"// Windows\n")
        (windows_header.parent / "stale.h").write_bytes(b"// stale\n")
        abi_headers = Mock(return_value=[portable_header, windows_header])
        stage = root / "stage"
        stage.mkdir()
        host.stage_package(
            SimpleNamespace(
                root=root, ffi=ffi, notice_root=root / "ThirdParty", abi_headers=abi_headers
            ),
            stage,
            {
                "LICENSE": b"SDK license\n",
                "ThirdParty/Runtime/COPYRIGHT.html": b"Original\r\nnotice\n",
                f"ThirdParty/{host.REGISTRY_NOTICE_INDEX}": b"internal index",
            },
        )
        self.assertEqual(
            {
                path.relative_to(stage).as_posix(): path.read_bytes()
                for path in stage.rglob("*")
                if path.is_file()
            },
            {
                "include/sdk.h": b"// portable\n",
                "include/windows/sdk_windows.h": b"// Windows\n",
                "licenses/LICENSE": b"SDK license\n",
                "licenses/Runtime/COPYRIGHT.html": b"Original\r\nnotice\n",
            },
        )
        abi_headers.assert_called_once_with(windows=True)
