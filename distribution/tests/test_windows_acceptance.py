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

from distribution import verify_native_host as host


class WindowsAcceptanceTests(unittest.TestCase):
    def test_both_sdks_run_their_own_fixtures_with_one_workspace_and_inspector(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        products = {}
        for kind in ("recognition", "rendering"):
            portable = root / f"{kind}.h"
            native = root / f"{kind}-windows.h"
            prefix = f"pointer_gesture_{kind}_"
            portable.write_text(f"void {prefix}portable(void);\nvoid unrelated(void);\n")
            native.write_text(f"void {prefix}windows(void);\n")
            products[kind] = SimpleNamespace(
                root=root,
                abi_headers=Mock(return_value=(portable, native)),
                symbol_prefix=prefix,
                build_sources=dict,
            )

        environments = {
            "recognition": {"PATH": "verified MSVC", "RUSTUP_AUTO_INSTALL": "1"},
            "rendering": {"PATH": "verified MSVC", "RUSTUP_AUTO_INSTALL": "0"},
        }
        opened, closed = [], []

        @contextlib.contextmanager
        def inspector(**_):
            scanner = Mock(return_value={"exports": []})
            opened.append(scanner)
            try:
                yield scanner
            finally:
                closed.append(scanner)

        def dll_paths(kind):
            built = root / kind / "cargo.dll"
            published = root / kind / "published.dll"
            return built, published, published, published

        def accept_product(_, **options):
            kind = options["product"]
            environment = environments[kind]
            self.assertFalse(closed)
            self.assertIs(options["configure_environment"](environment), environment)
            self.assertEqual(len(opened), 1)
            for index, path in enumerate(dll_paths(kind)):
                if index == 2:
                    (root / f"{kind}-windows.h").write_text(
                        f"void {products[kind].symbol_prefix}updated_windows(void);\n"
                    )
                self.assertEqual(options["inspect"](path), {"exports": []})
            return "x64"

        with (
            patch.object(host, "accept_x64", side_effect=accept_product) as accept,
            patch.object(host, "ffi_product", side_effect=lambda _, kind: products[kind]),
            patch.object(windows, "pe_inspector", create=True, side_effect=inspector) as prepare,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            host.main([])
        self.assertEqual(accept.call_count, 2)
        self.assertEqual(opened, closed)
        prepare.assert_called_once_with(cwd=root, env=environments["rendering"], target=host.TARGET)
        inspections = []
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
            product = products[kind]
            self.assertEqual(product.abi_headers.call_args_list, [call(windows=True)] * 4)
            inspections.extend(
                call(
                    path,
                    windows.MSVC_MACHINES["x64"],
                    {product.symbol_prefix + "portable", product.symbol_prefix + export},
                    allow_import=host.system_import,
                )
                for path, export in zip(
                    dll_paths(kind),
                    ("windows", "windows", "updated_windows", "updated_windows"),
                    strict=True,
                )
            )
        self.assertEqual(opened[0].call_args_list, inspections)

    def test_changed_compiler_environment_replaces_the_inspector(self):
        events = []

        @contextlib.contextmanager
        def inspector(*, env, **_):
            compiler = env["RUSTC"]
            events.append(("open", compiler))
            try:
                yield Mock()
            finally:
                events.append(("close", compiler))

        def accept_product(_, **options):
            options["configure_environment"]({"RUSTC": options["product"] + " rustc"})
            return "x64"

        with (
            patch.object(host, "accept_x64", side_effect=accept_product),
            patch.object(windows, "pe_inspector", side_effect=inspector),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            host.main([])
        self.assertEqual(
            events,
            [
                ("open", "recognition rustc"),
                ("close", "recognition rustc"),
                ("open", "rendering rustc"),
                ("close", "rendering rustc"),
            ],
        )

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
