#!/usr/bin/env python3
"""Check both gesture SDKs on native macOS or Windows hardware without publication."""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

from sdk_tooling import c_headers
from sdk_tooling import vm_environment as vm
from sdk_tooling.adapters import load, support_inputs
from sdk_tooling.artifacts import copy_sha256
from sdk_tooling.dotnet import build_managed, run_managed, subprocess_environment
from sdk_tooling.workspaces import temporary_workspace

from .dotnet_fixture import release_assembly, run_fixture
from .nuget import (
    consume_macos_candidates,
    consume_windows_candidates,
    pack_candidates,
    require_macos_host,
)
from .package_layout import KINDS, PackageLayout
from .source_identity import source_identity
from .verify_dotnet import build_binding_tests
from .windows_sdk import RID, TARGET, WindowsSDK, prepare_windows


def retain_verified_packages(root, feed, artifacts, rid, version):
    """Keep the native-tested feed pair under the current CI artifact root."""
    layouts = {kind: PackageLayout(root, kind) for kind in KINDS}
    packages = {}
    receipts = {}
    system = "windows" if rid.startswith("win-") else "macos"
    execution_field = "windowsExecuted" if system == "windows" else "macOSExecuted"
    if system == "windows" and rid != RID:
        raise ValueError("Windows package retention requires win-x64")
    for kind, sdk in layouts.items():
        package = feed / f"{sdk.managed_id}.{version}.nupkg"
        receipt = root / f".native-build/{system}/{kind}/package-check-{rid}.json"
        if receipt.is_symlink() or not receipt.is_file():
            raise ValueError(f"Missing native package receipt: {receipt.name} for {kind}")
        report = json.loads(receipt.read_text())
        if (
            not isinstance(report, dict)
            or report.get("result") != "passed"
            or report.get(execution_field) is not True
            or report.get("rid") != rid
            or report.get("package") != package.name
            or not re.fullmatch(r"[0-9a-f]{64}", str(report.get("sha256")))
        ):
            raise ValueError(f"Native package receipt does not match {package.name} for {rid}")
        if system == "windows":
            host = report.get("hostArchitecture")
            if host not in ("arm64", "x64") or any(
                report.get(key) != value for key, value in WindowsSDK.execution(host).items()
            ):
                raise ValueError(
                    "Runtime evidence must report the Windows host and x64 execution mode"
                )
        packages[kind] = package
        receipts[kind] = report
    if {path.name for path in feed.glob("*.nupkg")} != {path.name for path in packages.values()}:
        raise ValueError("Native feed must contain exactly the two validated packages")
    if (
        system == "windows"
        and receipts["recognition"]["hostArchitecture"] != receipts["rendering"]["hostArchitecture"]
    ):
        raise ValueError("Windows package receipts disagree with the execution host")
    for kind, report in receipts.items():
        expected = {
            f"{package_id}/{version}": receipts[layout.kind]["sha256"]
            for package_id, layout in layouts[kind].installed_packages.items()
        }
        if report.get("restoredPackages") != expected:
            raise ValueError(
                "Native package receipts disagree with the installed dependency closure"
            )

    destination = artifacts / "sdk-packages"
    if destination.exists() or destination.is_symlink():
        raise FileExistsError(f"Refusing to replace retained packages: {destination}")
    with temporary_workspace(artifacts, prefix="verified-nuget-") as temporary:
        staged = temporary / destination.name
        staged.mkdir()
        for kind, source in packages.items():
            if source.is_symlink() or not source.is_file():
                raise ValueError(f"Expected a regular package file: {source.name}")
            copy = staged / source.name
            with source.open("rb") as original, copy.open("xb") as target:
                checksum = copy_sha256(original, target)
            if checksum != receipts[kind]["sha256"]:
                raise ValueError(f"Package changed since native validation: {source.name}")
            filename = layouts[kind].native_filename(windows=system == "windows")
            with zipfile.ZipFile(copy) as package:
                runtime_files = [
                    item.filename
                    for item in package.infolist()
                    if item.filename.startswith("runtimes/") and not item.is_dir()
                ]
            if runtime_files != [f"runtimes/{rid}/native/{filename}"]:
                raise ValueError(f"Package does not contain exactly the {rid} asset: {source.name}")
        # The Rendering package is only usable alongside this exact Recognition package.
        staged.rename(destination)
    return destination


def retain_verified_native(root, feed, artifacts, version, env):
    """Transfer both x64 SDK builds that passed the native and package consumers."""
    tooling = load("artifacts")
    destination = artifacts / "sdk-windows"
    if destination.exists() or destination.is_symlink():
        raise FileExistsError(f"Refusing to replace retained native builds: {destination}")
    with (
        tooling.build_lock(root / ".native-build"),
        temporary_workspace(artifacts, prefix="verified-native-") as temporary,
    ):
        stage = temporary / destination.name
        for kind in KINDS:
            sdk = WindowsSDK(root, kind)
            sdk.env = env
            built = sdk.verify()
            receipt_data = (built / "native-build.json").read_bytes()
            receipt = json.loads(receipt_data)
            tested = json.loads((sdk.native / f"test-{RID}/result.json").read_bytes())
            if (
                tested.get("result") != "passed"
                or tested.get("rid") != RID
                or tested.get("nativeReceipt") != hashlib.sha256(receipt_data).hexdigest()
            ):
                raise ValueError(f"Native execution receipt changed for {kind}")
            library = sdk.library + ".dll"
            member = f"runtimes/{RID}/native/{library}"
            with zipfile.ZipFile(feed / f"{sdk.id}.{version}.nupkg") as package:
                with package.open(member) as stream:
                    if (
                        hashlib.file_digest(stream, "sha256").hexdigest()
                        != receipt["outputs"][library]
                    ):
                        raise ValueError(
                            f"Packaged Windows DLL differs from native acceptance for {kind}"
                        )
            copy = stage / kind / RID
            shutil.copytree(built, copy, symlinks=True)
            copied = tooling.hashes(tooling.files(copy), copy)
            if copied != receipt["outputs"] | {"native-build.json": tested["nativeReceipt"]}:
                raise ValueError(f"Staged native build differs from Windows acceptance for {kind}")
        stage.rename(destination)


def check_windows_example(root, dotnet, env, *, desktop_input, artifacts):
    project = root / "bindings/dotnet/examples/windows"
    settings = dict(
        cwd=root,
        env=env,
        properties={"NativeRid": RID, "UseSharedCompilation": "false"},
        sources=("https://api.nuget.org/v3/index.json",),
        verify_style=True,
    )
    if not desktop_input:
        build_managed(dotnet, project, **settings)
        return

    with temporary_workspace(None, prefix="pointer-native-ui-") as directory:
        try:
            run_managed(dotnet, project, arguments=("--verify", directory), **settings)
        finally:
            report = directory / "result.json"
            if report.exists():
                print(report.read_text())
            if artifacts and any(directory.iterdir()):
                shutil.copytree(directory, artifacts / "pointer-gestures-ui")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--architecture", required=True, choices=("arm64", "x86_64"))
    parser.add_argument(
        "--export-native", action="store_true", help="Retain both accepted x64 builds"
    )
    parser.add_argument(
        "--desktop-input",
        action="store_true",
        help="Install global input hooks and inject into an owned isolated Windows fixture",
    )
    args = parser.parse_args()
    if args.export_native and sys.platform != "win32":
        parser.error("--export-native requires Windows")
    if args.desktop_input and sys.platform != "win32":
        parser.error("--desktop-input requires Windows")
    root = Path(__file__).resolve().parents[1]
    source_commit, fingerprint = source_identity(root)
    tooling = support_inputs(root)
    artifacts = vm.artifacts_dir()
    if args.export_native and artifacts is None:
        parser.error("--export-native requires an acceptance artifact directory")
    if artifacts:
        artifacts.mkdir(parents=True, exist_ok=True)
    machine = platform.machine().lower()
    machine = {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    native = os.environ.get("PROCESSOR_ARCHITEW6432") or os.environ.get(
        "PROCESSOR_ARCHITECTURE", machine
    )
    native = {"amd64": "x86_64", "aarch64": "arm64"}.get(native.lower(), native.lower())
    if machine != args.architecture or native != args.architecture:
        raise SystemExit("Run the requested architecture natively; emulation is separate evidence.")
    if sys.platform not in ("darwin", "win32"):
        raise SystemExit("This check requires macOS or Windows.")
    env = dict(subprocess_environment(), DOTNET_CLI_UI_LANGUAGE="en")
    is_windows = sys.platform == "win32"
    if is_windows:
        rid = RID
        env, host, tools, dotnet = prepare_windows(root, env=env, msvc=True)
        execution = WindowsSDK.execution(host)
        windows_sdks = {kind: WindowsSDK(root, kind, env=env, dotnet=dotnet) for kind in KINDS}
    else:
        dotnet = env.get("DOTNET_BIN") or shutil.which("dotnet")
        if not dotnet:
            raise SystemExit("Install a native .NET 10 SDK or set DOTNET_BIN.")
        rid = "osx-x64" if args.architecture == "x86_64" else "osx-arm64"
        require_macos_host(rid, dotnet, env)
        execution = {}

    def run(command, cwd=root):
        subprocess.run([str(value) for value in command], cwd=cwd, env=env, check=True)

    def retain_receipts():
        if not artifacts:
            return
        for kind in KINDS:
            native = root / ".native-build" / system / kind
            receipts = [(native / f"package-check-{rid}.json", "package")]
            if system == "windows":
                receipts.extend(
                    [
                        (native / rid / "native-build.json", "native"),
                        (native / f"test-{rid}" / "result.json", "c-rust"),
                    ]
                )
            for source, name in receipts:
                if source.is_file():
                    shutil.copyfile(source, artifacts / ("pointer-" + kind + "-" + name + ".json"))

    system = "windows" if is_windows else "macos"
    if is_windows:
        run(
            [
                "cargo",
                "fetch",
                "--locked",
                "--target",
                TARGET,
            ]
        )
        notice_index = root / "ThirdParty/registry-notices.json"
        retained_index = notice_index.read_bytes()
        c_headers.prepare_generated(root, env=env)
        for operation in (WindowsSDK.build, WindowsSDK.test_native):
            for sdk in windows_sdks.values():
                operation(sdk, host, tools)
            if notice_index.read_bytes() != retained_index:
                raise SystemExit(
                    "Native validation changed the retained notice index; update and verify its source first."
                )
            retain_receipts()
    else:
        run(["make", "test-ffi"])

    if is_windows:
        build_binding_tests(root, dotnet, env)
        assemblies = {
            kind: release_assembly(sdk.layout.tests) for kind, sdk in windows_sdks.items()
        }
        libraries = tuple(
            sdk.native / rid / sdk.layout.native_filename(windows=True)
            for sdk in windows_sdks.values()
        )
        for kind, assembly in assemblies.items():
            layout = windows_sdks[kind].native / f"test-{rid}/layout.txt"
            run_fixture(
                dotnet,
                assembly,
                cwd=root,
                env=env,
                libraries=libraries,
                arguments=("--abi-layout", layout),
            )

        if args.desktop_input:
            windows_sdks["recognition"].test_input(host, managed_assembly=assemblies["recognition"])
        check_windows_example(
            root, dotnet, env, desktop_input=args.desktop_input, artifacts=artifacts
        )
    # Package the same runtimes and C declarations the native checks exercised.
    version = "0.1.0-native." + (fingerprint or source_commit)[:12]
    with temporary_workspace(None, prefix="pointer-native-feed-") as directory:
        pack_candidates(root, (rid,), version, directory, kinds=KINDS, env=env, dotnet=dotnet)
        if is_windows:
            consume_windows_candidates(windows_sdks.values(), version, directory, host=host)
        else:
            consume_macos_candidates(
                root, rid, version, directory, kinds=KINDS, env=env, dotnet=dotnet, execute=True
            )
        if support_inputs(root) != tooling:
            raise ValueError("The SDK's local build tools changed during native acceptance")
        if artifacts:
            feed = retain_verified_packages(root, directory, artifacts, rid, version)
            if args.export_native:
                retain_verified_native(root, feed, artifacts, version, env)
    result = {
        "result": "passed",
        "system": platform.platform(),
        "architecture": machine,
        "runtime": rid,
        **execution,
        "toolInputs": tooling,
        "source": source_commit,
        "sourceFingerprint": fingerprint,
        "desktopInput": args.desktop_input,
        "scope": "C interop and clean .NET package consumers. Windows also checks Rust and managed sources. Desktop-input opt-in exercises the owned receiver, WinForms overlay and native input.",
    }
    if artifacts:
        retain_receipts()
        (artifacts / f"pointer-gestures-{system}.json").write_text(
            json.dumps(result, indent=2) + "\n"
        )
    print(json.dumps(result))


if __name__ == "__main__":
    main()
