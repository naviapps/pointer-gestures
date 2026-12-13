"""Exercise Pointer Gestures' Windows delivery policy."""

import contextlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

from sdk_tooling import windows

from distribution import verify_native_host as host


class WindowsAcceptanceTests(unittest.TestCase):
    def test_both_sdks_run_their_own_fixtures_and_share_workspace_checks(self):
        with (
            patch.object(host, "accept_x64", return_value="x64") as accept,
            patch.object(host, "ffi_product", return_value=SimpleNamespace(build_sources=dict)),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            host.main([])
        self.assertEqual(accept.call_count, 2)
        for index, kind in enumerate(("recognition", "rendering")):
            options = accept.call_args_list[index].kwargs
            self.assertEqual(options["product"], kind)
            self.assertEqual(options["c_fixture"], f"crates/{kind}-ffi/tests/c/layout.c")
            self.assertEqual(
                options["additional_c_fixtures"],
                (f"crates/{kind}-ffi/tests/c/ownership.c", f"fixtures/consumers/c/{kind}.c"),
            )
            self.assertEqual(options["c_standard"], "c11")
            self.assertEqual(options["receipt_name"], f"pointer-gestures-{kind}-windows.json")
            self.assertEqual(options["workspace_checks"], index == 0)
            self.assertIsNone(options["sdk_fixture"])
            self.assertIn("distribution/verify_native_host.py", options["source_inputs"]())

    def test_desktop_probe_requires_opt_in_and_rejects_hosted_actions(self):
        with (
            patch.dict(os.environ, GITHUB_ACTIONS="true"),
            patch.object(host, "accept_product") as accept,
            contextlib.redirect_stderr(io.StringIO()),
            self.assertRaises(SystemExit) as error,
        ):
            host.main(["--desktop-input"])
        self.assertEqual(error.exception.code, 2)
        accept.assert_not_called()

        with (
            patch.dict(os.environ, GITHUB_ACTIONS="false"),
            patch.object(host, "accept_x64", return_value="x64") as accept,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            host.main(["--sdk", "rendering", "--desktop-input"])
        options = accept.call_args.kwargs
        self.assertEqual(options["product"], "rendering")
        self.assertTrue(options["workspace_checks"])
        candidate = Path("candidate")
        run = Mock()
        with patch.object(windows, "require_pe_machine") as machine:
            options["sdk_fixture"](candidate, run)
        program = candidate / "target" / host.TARGET / "release/examples/desktop_overlay_probe.exe"
        machine.assert_called_once_with(program, "x64")
        run.assert_called_with(program, "--owned-desktop")

    def test_exports_come_from_both_public_headers(self):
        for kind in ("recognition", "rendering"):
            with self.subTest(kind=kind), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                portable = root / "portable.h"
                native_header = root / "windows.h"
                prefix = f"pointer_gesture_{kind}_"
                portable.write_text(f"void {prefix}portable(void);\nvoid unrelated(void);\n")
                native_header.write_text(f"void {prefix}windows(void);\n")
                native = SimpleNamespace(
                    root=root,
                    abi_headers=lambda **_: (portable, native_header),
                    symbol_prefix=prefix,
                )
                with patch.object(windows, "inspect_pe") as inspect:
                    host.inspect_library(native, root / "sdk.dll", env={})
                self.assertEqual(
                    inspect.call_args.args,
                    (
                        root / "sdk.dll",
                        windows.MSVC_MACHINES["x64"],
                        {prefix + "portable", prefix + "windows"},
                    ),
                )
                self.assertEqual(inspect.call_args.kwargs["target"], host.TARGET)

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

    def test_package_includes_headers_and_preserves_original_notice_bytes(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        ffi = root / "ffi"
        windows_include = ffi / "include/windows"
        windows_include.mkdir(parents=True)
        (ffi / "include/sdk.h").write_bytes(b"// portable\n")
        (windows_include / "sdk_windows.h").write_bytes(b"// Windows\n")
        stage = root / "stage"
        stage.mkdir()
        host.stage_package(
            SimpleNamespace(root=root, ffi=ffi, notice_root=root / "ThirdParty"),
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
