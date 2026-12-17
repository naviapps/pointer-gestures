"""Accept Pointer Gestures on a native Windows host using the x64 target."""

import argparse
import os
import shutil
from functools import partial
from pathlib import Path, PurePosixPath

from sdk_tooling import windows
from sdk_tooling.artifacts import hashes
from sdk_tooling.cargo import REGISTRY_NOTICE_INDEX
from sdk_tooling.native_plan import ffi_product
from sdk_tooling.windows_delivery import TARGET, X64Acceptance, accept_x64_batch

ROOT = Path(__file__).resolve().parents[1]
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


def desktop_probes(candidate, run):
    probes = (
        ("pointer-gesture-recognition-windows", "desktop_probe", ()),
        ("pointer-gesture-rendering-windows", "desktop_overlay_probe", ("--owned-desktop",)),
    )
    target = candidate / "target"
    completed = []
    for package, example, args in probes:
        run(
            "cargo",
            "build",
            "--package",
            package,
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
        run(program, *args)
        completed.append(example)
    return {"desktopProbes": completed}


def recognition_acceptance(*, desktop_input):
    native = ffi_product(ROOT, "recognition")

    def build_sources():
        driver = ROOT / "distribution/verify_native_host.py"
        return native.build_sources() | hashes([driver], ROOT)

    return X64Acceptance(
        product="recognition",
        c_fixture="crates/recognition-ffi/tests/c/layout.c",
        additional_c_fixtures=(
            "crates/recognition-ffi/tests/c/ownership.c",
            "fixtures/consumers/c/recognition.c",
        ),
        c_standard="c11",
        source_inputs=build_sources,
        allow_import=system_import,
        stage_extra=partial(stage_package, native),
        sdk_fixture=desktop_probes if desktop_input else None,
        receipt_name="pointer-gestures-recognition-windows.json",
    )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--desktop-input",
        action="store_true",
        help="Run the Rust input and overlay probes in an owned isolated Windows desktop",
    )
    args = parser.parse_args(argv)
    if args.desktop_input and os.environ.get("GITHUB_ACTIONS") == "true":
        parser.error("Desktop probes require an owned isolated Windows desktop")
    host = accept_x64_batch(ROOT, (recognition_acceptance(desktop_input=args.desktop_input),))
    print(f"Windows x64 Pointer Gestures acceptance passed on {host}.")


if __name__ == "__main__":
    main()
