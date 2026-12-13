#!/usr/bin/env python3
"""Build and test the Windows x64 SDK and native input adapter."""

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path, PurePosixPath

from sdk_tooling import c_headers
from sdk_tooling.adapters import load
from sdk_tooling.artifacts import build_lock, file_sha256, files, hashes, write_json
from sdk_tooling.cargo import REGISTRY_NOTICE_INDEX
from sdk_tooling.native_plan import ffi_product
from sdk_tooling.windows import MSVC_MACHINES, MSVC_TARGETS
from sdk_tooling.windows_delivery import RID, TARGET, run_c_fixtures, stage_verified_library
from sdk_tooling.workspaces import temporary_workspace

KINDS = ("recognition", "rendering")
MACHINE = MSVC_MACHINES["x64"]
# ProcessPrng uses Windows' BCryptPrimitives; external CRT redistributables stay excluded.
SYSTEM_DLLS = {
    "kernel32.dll",
    "kernelbase.dll",
    "ntdll.dll",
    "advapi32.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "ws2_32.dll",
    "userenv.dll",
    "synchronization.dll",
    "ole32.dll",
    "shell32.dll",
    "user32.dll",
    "gdi32.dll",
}


def inspect_pe(path, machine, symbols):
    def allowed(name):
        return (
            name in SYSTEM_DLLS or name.startswith(("api-ms-win-", "ext-ms-win-"))
        ) and not name.startswith("api-ms-win-crt-")

    return load("windows").inspect_pe(path, machine, symbols, allow_import=allowed)


def public_exports(ffi, kind):
    return set(
        re.findall(
            rf"\b(pointer_gesture_{kind}_\w+)\s*\(",
            "\n".join(p.read_text() for p in (ffi / "include").rglob("*.h")),
        )
    )


def sdk_environment(env=None):
    return dict(
        os.environ if env is None else env,
        RUSTUP_AUTO_INSTALL="0",
        CARGO_PROFILE_RELEASE_STRIP="none",
    )


def prepare_windows():
    if sys.platform != "win32":
        raise ValueError("This check requires a Windows worker")
    windows = load("windows")
    host = windows.host_architecture()
    env, tools = windows.native_msvc_environment(host, sdk_environment(), target_architecture="x64")
    return env, host, tools


class WindowsSDK:
    def __init__(self, root, kind="recognition", *, env=None):
        self.root = root.resolve()
        self.kind = kind
        self.product = ffi_product(self.root, kind)
        self.ffi = self.product.ffi
        self.package = self.product.package
        self.native = self.root / ".native-build/windows" / kind
        self.env = sdk_environment(env)

    @property
    def symbols(self):
        return public_exports(self.ffi, self.kind)

    def run(self, args, **kwargs):
        subprocess.run([str(a) for a in args], cwd=self.root, env=self.env, check=True, **kwargs)

    def sources(self):
        # Native build and acceptance drivers are part of the local receipt policy.
        distribution = self.root / "distribution"
        return self.product.build_sources() | hashes(
            (
                distribution / "verify_native_host.py",
                distribution / "windows_sdk.py",
            ),
            self.root,
        )

    def rust(self):
        compiler = subprocess.check_output(
            ["rustc", "--version", "--verbose"], cwd=self.root, env=self.env, text=True
        )
        if not compiler.startswith("rustc " + self.product.compiler + " "):
            raise ValueError("Preinstall pinned Rust " + self.product.compiler)
        return compiler

    def check(self, products):
        self.rust()
        self.run(
            [
                "cargo",
                "check",
                "--workspace",
                "--all-targets",
                "--locked",
                "--offline",
                "--target",
                TARGET,
            ]
        )
        clang = shutil.which("clang")
        if clang:
            for product in products:
                self.run(
                    [
                        clang,
                        "--target=" + TARGET,
                        "-std=c11",
                        "-ffreestanding",
                        "-fsyntax-only",
                        "-I" + str(product.ffi / "include"),
                        product.ffi / "tests/c/layout.c",
                    ]
                )
        else:
            print(
                "Clang unavailable: cross-target C layouts not checked. Run test-native on each Windows target."
            )
        print(f"Portable checks passed for {RID}. No Windows DLL linked or executed.")

    @staticmethod
    def execution(host):
        return {
            "hostArchitecture": host,
            "targetArchitecture": "x64",
            "executionMode": "x64-emulation" if host == "arm64" else "native",
        }

    def build(self, host, tools):
        symbols = self.symbols

        def stage(stage, notices):
            shutil.copytree(self.ffi / "include", stage / "include")
            licenses = stage / "licenses"
            licenses.mkdir()
            (licenses / "LICENSE").write_bytes(notices["LICENSE"])
            for name, data in notices.items():
                if name == "LICENSE":
                    continue
                path = PurePosixPath(name).relative_to("ThirdParty")
                if path.name == REGISTRY_NOTICE_INDEX:
                    continue
                output = licenses / path
                output.parent.mkdir(parents=True, exist_ok=True)
                with output.open("xb") as stream:
                    stream.write(data)

        load("windows").build_library(
            self.product,
            self.env,
            tools=tools,
            architecture="x64",
            output_root=self.native,
            native_host=host,
            source_inputs=self.sources,
            inspect=lambda path: inspect_pe(path, MACHINE, symbols),
            stage_extra=stage,
        )
        print(f"Built and inspected {RID}. Windows execution is a separate check.")

    def verify(self):
        symbols = self.symbols
        return load("windows").verify_artifact(
            self.product,
            "x64",
            output_root=self.native,
            source_inputs=self.sources,
            environment=self.env,
            inspect=lambda path: inspect_pe(path, MACHINE, symbols),
        )

    def test_native(self, host, tools):
        if f"host: {MSVC_TARGETS[host]}" not in self.rust().splitlines():
            raise ValueError("Use the pinned Windows Rust compiler for the host architecture")
        c = self.ffi / "tests/c"
        fixtures = (
            c / "layout.c",
            c / "ownership.c",
            self.root / f"fixtures/consumers/c/{self.kind}.c",
        )
        work = self.native / ("test-" + RID)
        with build_lock(self.root / ".native-build"):
            built, receipt = self.verify()
            receipt_hash = file_sha256(built / "native-build.json")
            inventory = receipt["outputs"] | {"native-build.json": receipt_hash}
            with temporary_workspace(self.native, prefix="c-fixtures-") as candidate:
                library = stage_verified_library(self.product, built, candidate, receipt)
                staged = {path.name: inventory[path.name] for path in library}

                def verify_inputs():
                    if (
                        hashes(library, candidate) != staged
                        or hashes(files(built), built) != inventory
                    ):
                        raise ValueError(
                            "The tested Windows inputs differ from the verified build output"
                        )

                run_c_fixtures(
                    library[0],
                    fixtures,
                    include_dir=built / "include",
                    tools=tools,
                    env=self.env,
                    verify_inputs=verify_inputs,
                    standard="c11",
                )
                packages = (
                    f"pointer-gesture-{self.kind}",
                    self.package,
                    f"pointer-gesture-{self.kind}-windows",
                )
                self.run(
                    [
                        "cargo",
                        "test",
                        *[arg for package in packages for arg in ("-p", package)],
                        "--locked",
                        "--offline",
                        "--target",
                        TARGET,
                    ]
                )
                verify_inputs()
            if work.resolve() != work:
                raise ValueError("Windows acceptance results must use an ordinary directory")
            work.mkdir(parents=True, exist_ok=True)
            write_json(
                work / "result.json",
                {
                    "rid": RID,
                    **self.execution(host),
                    "nativeReceipt": receipt_hash,
                    "cCaller": file_sha256(c / "ownership.c"),
                    "result": "passed",
                },
            )
        print(
            f"Windows C layout, ownership, installed consumer and Rust tests passed for {RID} on {host}."
        )

    def test_desktop(self, host):
        """Exercise the native adapter on an explicitly selected, owned Windows desktop."""
        self.verify()
        if f"host: {MSVC_TARGETS[host]}" not in self.rust().splitlines():
            raise ValueError("Use the pinned Windows Rust compiler for the host architecture")
        example = "desktop_probe" if self.kind == "recognition" else "desktop_overlay_probe"
        target_dir = self.native / "target"
        self.run(
            [
                "cargo",
                "build",
                "-p",
                f"pointer-gesture-{self.kind}-windows",
                "--example",
                example,
                "--release",
                "--locked",
                "--offline",
                "--target",
                TARGET,
                "--target-dir",
                target_dir,
            ]
        )
        program = target_dir / TARGET / "release/examples" / (example + ".exe")
        load("windows").require_pe_machine(program, "x64")
        args = ["--owned-desktop"] if self.kind == "rendering" else []
        self.run([program, *args])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "command",
        choices=("check", "build", "verify", "test-native", "test-desktop"),
    )
    parser.add_argument("--sdk", choices=KINDS)
    args = parser.parse_args()
    command = args.command
    selected = (args.sdk,) if args.sdk else KINDS
    root = Path(__file__).resolve().parents[1]
    try:
        c_headers.prepare_generated(root, product=args.sdk)
        if command == "check":
            sdk = WindowsSDK(root, selected[0])
            sdk.check([ffi_product(root, kind) for kind in selected])
            return
        env = host = tools = None
        if command != "verify":
            env, host, tools = prepare_windows()
        for kind in selected:
            sdk = WindowsSDK(root, kind, env=env)
            if command == "build":
                sdk.build(host, tools)
            elif command == "verify":
                sdk.verify()
            elif command == "test-native":
                sdk.test_native(host, tools)
            else:
                sdk.test_desktop(host)
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, str(error) + "\n")


if __name__ == "__main__":
    main()
