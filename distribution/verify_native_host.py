"""Accept both Windows x64 Pointer Gestures SDKs on a native Windows host."""

import argparse
import os
import shutil
from contextlib import ExitStack
from functools import partial
from pathlib import Path, PurePosixPath

from sdk_tooling import windows
from sdk_tooling.artifacts import hashes
from sdk_tooling.cargo import REGISTRY_NOTICE_INDEX
from sdk_tooling.native_plan import ffi_product
from sdk_tooling.windows_delivery import TARGET, accept_x64

ROOT = Path(__file__).resolve().parents[1]
PRODUCTS = ("recognition", "rendering")
SYSTEM_DLLS = {
    "advapi32.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "gdi32.dll",
    "kernel32.dll",
    "kernelbase.dll",
    "ntdll.dll",
    "ole32.dll",
    "shell32.dll",
    "synchronization.dll",
    "user32.dll",
    "userenv.dll",
    "ws2_32.dll",
}


def system_import(name):
    return (
        name in SYSTEM_DLLS or name.startswith(("api-ms-win-", "ext-ms-win-"))
    ) and not name.startswith("api-ms-win-crt-")


def stage_package(native, stage, notices):
    include = native.ffi / "include"
    for header in native.abi_headers(windows=True):
        output = stage / "include" / header.relative_to(include)
        output.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(header, output)
    licenses = stage / "licenses"
    licenses.mkdir()
    (licenses / "LICENSE").write_bytes(notices["LICENSE"])
    notice_root = native.notice_root.relative_to(native.root).as_posix()
    for name, data in notices.items():
        if name == "LICENSE":
            continue
        path = PurePosixPath(name).relative_to(notice_root)
        if path.name == REGISTRY_NOTICE_INDEX:
            continue
        output = licenses / path
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open("xb") as stream:
            stream.write(data)


def desktop_probe(kind, candidate, run):
    example = "desktop_probe" if kind == "recognition" else "desktop_overlay_probe"
    target = candidate / "target"
    run(
        "cargo",
        "build",
        "--package",
        f"pointer-gesture-{kind}-windows",
        "--example",
        example,
        "--release",
        "--locked",
        "--offline",
        "--target",
        TARGET,
        "--target-dir",
        target,
    )
    program = target / TARGET / "release/examples" / (example + ".exe")
    windows.require_pe_machine(program, "x64")
    args = ("--owned-desktop",) if kind == "rendering" else ()
    run(program, *args)
    return {"desktopProbe": example}


def accept_product(kind, *, workspace_checks, desktop_input, get_inspector):
    native = ffi_product(ROOT, kind)

    def build_sources():
        driver = ROOT / "distribution/verify_native_host.py"
        return native.build_sources() | hashes([driver], ROOT)

    scan = None

    def configure_environment(env):
        nonlocal scan
        scan = get_inspector(native.root, dict(env, RUSTUP_AUTO_INSTALL="0"))
        return env

    def inspect(path):
        if scan is None:
            raise RuntimeError("Select the Windows PE inspector environment before scanning")
        return scan.inspect_c_header(
            path,
            windows.MSVC_MACHINES["x64"],
            native.abi_headers(windows=True),
            native.symbol_prefix,
            allow_import=system_import,
        )

    return accept_x64(
        ROOT,
        product=kind,
        c_fixture=f"crates/{kind}-ffi/tests/c/layout.c",
        additional_c_fixtures=(
            f"crates/{kind}-ffi/tests/c/ownership.c",
            f"fixtures/consumers/c/{kind}.c",
        ),
        c_standard="c11",
        configure_environment=configure_environment,
        source_inputs=build_sources,
        inspect=inspect,
        stage_extra=partial(stage_package, native),
        workspace_checks=workspace_checks,
        sdk_fixture=partial(desktop_probe, kind) if desktop_input else None,
        receipt_name=f"pointer-gestures-{kind}-windows.json",
    )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", choices=PRODUCTS, help="Accept one SDK instead of both")
    parser.add_argument(
        "--desktop-input",
        action="store_true",
        help="Run the Rust input and overlay probes in an owned isolated Windows desktop",
    )
    args = parser.parse_args(argv)
    if args.desktop_input and os.environ.get("GITHUB_ACTIONS") == "true":
        parser.error("Desktop probes require an owned isolated Windows desktop")
    with ExitStack() as session:
        selected = scan = None

        def get_inspector(cwd, env):
            nonlocal selected, scan
            inputs = (cwd, env)
            if selected != inputs:
                session.close()
                scan = session.enter_context(windows.pe_inspector(cwd=cwd, env=env, target=TARGET))
                selected = inputs
            return scan

        for index, kind in enumerate((args.sdk,) if args.sdk else PRODUCTS):
            host = accept_product(
                kind,
                workspace_checks=index == 0,
                desktop_input=args.desktop_input,
                get_inspector=get_inspector,
            )
            print(f"Windows x64 Pointer Gestures {kind} acceptance passed on {host}.")


if __name__ == "__main__":
    main()
