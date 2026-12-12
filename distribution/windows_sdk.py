#!/usr/bin/env python3
"""Local Windows MSVC/.NET SDK build, inspection and package round-trip."""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

from sdk_tooling import c_headers
from sdk_tooling.adapters import load
from sdk_tooling.artifacts import file_sha256, hashes
from sdk_tooling.dotnet import pinned_sdk_version
from sdk_tooling.native_plan import ffi_product
from sdk_tooling.windows import MSVC_MACHINES, MSVC_TARGETS
from sdk_tooling.windows_delivery import RID, TARGET

from .abi_layout import report_layout
from .dotnet_fixture import console_project, release_assembly
from .nuget import NuGetSDK, consume_windows_candidates, pack_candidates
from .package_layout import KINDS, PackageLayout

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


def public_exports(layout):
    prefix = layout.kind
    return set(
        re.findall(
            rf"\b(pointer_gesture_{prefix}_\w+)\s*\(",
            "\n".join(p.read_text() for p in (layout.ffi / "include").rglob("*.h")),
        )
    )


def sdk_environment(env=None):
    return dict(
        os.environ if env is None else env,
        RUSTUP_AUTO_INSTALL="0",
        CARGO_PROFILE_RELEASE_STRIP="none",
        DOTNET_CLI_TELEMETRY_OPTOUT="1",
        DOTNET_CLI_UI_LANGUAGE="en",
        DOTNET_CLI_USE_MSBUILD_SERVER="0",
        MSBUILDDISABLENODEREUSE="1",
    )


def prepare_windows(root, *, env=None, msvc=False, managed=True):
    if sys.platform != "win32":
        raise ValueError("This check requires a Windows worker")
    windows = load("windows")
    host = windows.host_architecture()
    if host not in MSVC_TARGETS:
        raise ValueError("Use native ARM64 or x64 Windows tools")
    env = sdk_environment(env)
    tools = dotnet = None
    if msvc and managed:
        env, tools, dotnet = windows.native_environment(host, env, target_architecture="x64")
    elif msvc:
        env, tools = windows.native_msvc_environment(host, env, target_architecture="x64")
    elif managed:
        dotnet = windows.target_dotnet(host, "x64", env)
    if managed:
        version = subprocess.check_output(
            [dotnet, "--version"], cwd=root, env=env, text=True
        ).strip()
        if version != pinned_sdk_version(root):
            raise ValueError("Use the pinned x64 .NET SDK from global.json")
    return env, host, tools, dotnet


class WindowsSDK:
    def __init__(self, root, kind="recognition", *, env=None, dotnet=None):
        self.root = root.resolve()
        self.layout = PackageLayout(self.root, kind)
        self.ffi = self.layout.ffi
        self.product = ffi_product(self.root, kind)
        self.package = self.product.package
        self.library = self.product.library
        self.csproj = self.layout.project
        self.id = self.csproj.stem
        self.native = self.root / ".native-build/windows" / kind
        self.env = sdk_environment(env)
        self.dotnet = dotnet or self.env.get("DOTNET_BIN") or shutil.which("dotnet") or "dotnet"
        self.nuget = NuGetSDK(self.root, kind, self.env, self.dotnet, self.native)

    @property
    def symbols(self):
        return public_exports(self.layout)

    def run(self, args, **kwargs):
        subprocess.run([str(a) for a in args], cwd=self.root, env=self.env, check=True, **kwargs)

    def sources(self):
        # Package and consumer inputs are tracked by the separate acceptance evidence.
        distribution = self.root / "distribution"
        return self.product.build_sources() | hashes(
            (
                distribution / "package_layout.py",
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

    def check(self, layouts):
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
            for layout in layouts:
                self.run(
                    [
                        clang,
                        "--target=" + TARGET,
                        "-std=c11",
                        "-ffreestanding",
                        "-fsyntax-only",
                        "-I" + str(layout.ffi / "include"),
                        layout.ffi / "tests/c/layout.c",
                    ]
                )
        else:
            print(
                "Clang unavailable: cross-target C layouts not checked. Run test-native on each Windows target."
            )
        load("dotnet").build_managed(
            self.dotnet,
            self.csproj,
            cwd=self.root,
            env=self.env,
            nuget_config=self.root / "bindings/dotnet/NuGet.Config",
            properties={"UseSharedCompilation": "false", "SdkNativeRuntimeAssets": ""},
            verify_style=True,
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

        def stage(stage):
            shutil.copytree(self.ffi / "include", stage / "include")
            shutil.copytree(
                self.root / "ThirdParty",
                stage / "licenses",
                ignore=shutil.ignore_patterns(".DS_Store", "registry-notices.json"),
            )
            shutil.copyfile(self.root / "LICENSE", stage / "licenses/LICENSE")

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
        directory, _ = load("windows").verify_artifact(
            self.product,
            "x64",
            output_root=self.native,
            source_inputs=self.sources,
            environment=self.env,
            inspect=lambda path: inspect_pe(path, MACHINE, symbols),
        )
        return directory

    def test_native(self, host, tools):
        directory = self.verify()
        if f"host: {MSVC_TARGETS[host]}" not in self.rust().splitlines():
            raise ValueError("Use the pinned Windows Rust compiler for the host architecture")
        work = self.native / ("test-" + RID)
        work.mkdir(parents=True, exist_ok=True)
        program = work / "ownership.exe"
        report_layout(self.ffi, work, compiler=[tools / "cl.exe"], env=self.env, windows=True)
        load("c_compiler").compile_c(
            self.ffi / "tests/c/ownership.c",
            output=program,
            compiler=[tools / "cl.exe"],
            cwd=self.root,
            env=self.env,
            include_dirs=[self.ffi / "include"],
            libraries=[directory / (self.library + ".dll.lib")],
            standard="c11",
            style="msvc",
        )
        load("windows").require_pe_machine(program, "x64")
        library = directory / (self.library + ".dll")
        staged = work / library.name
        expected = load("artifacts").stage_file(library, staged)
        load("windows").require_pe_machine(staged, "x64")
        subprocess.run([str(program)], cwd=work, env=self.env, check=True)
        if file_sha256(staged) != expected or file_sha256(library) != expected:
            raise ValueError("The tested DLL differs from the verified build output")
        packages = ["pointer-gesture-" + self.layout.kind, self.package]
        packages.append("pointer-gesture-" + self.layout.kind + "-windows")
        self.run(
            [
                "cargo",
                "test",
                *[value for package in packages for value in ("-p", package)],
                "--locked",
                "--offline",
                "--target",
                TARGET,
            ]
        )
        (work / "result.json").write_text(
            json.dumps(
                {
                    "rid": RID,
                    **self.execution(host),
                    "nativeReceipt": file_sha256(directory / "native-build.json"),
                    "cCaller": file_sha256(self.ffi / "tests/c/ownership.c"),
                    "result": "passed",
                },
                indent=2,
            )
            + "\n"
        )
        print(f"Windows C ownership and Rust tests passed for {RID} on {host}.")

    def test_input(self, host, *, managed_assembly=None):
        """Explicitly install hooks/inject input in an owned interactive Windows desktop."""
        if self.package != "pointer-gesture-recognition-ffi":
            raise ValueError("Desktop input belongs to the recognition adapter")
        directory = self.verify()
        if f"host: {MSVC_TARGETS[host]}" not in self.rust().splitlines():
            raise ValueError("Use the pinned Windows Rust compiler for the host architecture")
        self.run(
            [
                "cargo",
                "build",
                "-p",
                "pointer-gesture-recognition-windows",
                "--example",
                "desktop_probe",
                "--release",
                "--locked",
                "--offline",
                "--target",
                TARGET,
                "--target-dir",
                self.native / "target",
            ]
        )
        program = self.native / "target" / TARGET / "release/examples/desktop_probe.exe"
        load("windows").require_pe_machine(program, "x64")
        self.run([program])
        if managed_assembly is None:
            project = self.layout.tests
            load("dotnet").build_managed(
                self.dotnet,
                project,
                cwd=self.root,
                env=self.env,
                properties={"UseSharedCompilation": "false"},
                verify_style=True,
            )
            managed_assembly = release_assembly(project)
        library = self.library + ".dll"
        shutil.copyfile(directory / library, managed_assembly.parent / library)
        self.run([self.dotnet, managed_assembly, "--windows-input"])

    def native_asset(self):
        name = self.library + ".dll"
        return self.verify() / name, name

    def test_package(self, host, version, feed):
        self.nuget.package_consumer(
            RID,
            version,
            feed,
            execute=True,
            probe=self.native_loading_probe,
            evidence=self.execution(host),
        )

    def check_package(self, version, feed):
        self.nuget.package_consumer(RID, version, feed, execute=False)

    def native_loading_probe(self, work, package_output, env):
        """Exercise packaged managed code without NuGet's native probing metadata."""
        probe = work / "native-loading"
        probe.mkdir()
        project = console_project(references=package_output.glob("NaviApps.PointerGestures.*.dll"))
        project_path = probe / "Probe.csproj"
        ET.ElementTree(project).write(project_path, encoding="utf-8")
        recognition = self.id.endswith(".Recognition")
        source = """using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;
using $NAMESPACE;
if (args.Length > 0)
    NativeLibrary.SetDllImportResolver(typeof($TYPE).Assembly,
        (name, assembly, searchPath) => name == "$LIBRARY" ? NativeLibrary.Load(args[0]) : IntPtr.Zero);
try
{
    $OPERATION
    var path = Process.GetCurrentProcess().Modules.Cast<ProcessModule>()
        .Single(m => m.ModuleName.Equals("$LIBRARY.dll", StringComparison.OrdinalIgnoreCase)).FileName;
    Console.WriteLine(JsonSerializer.Serialize(new { state = "loaded", path }));
}
catch (DllNotFoundException) { Console.WriteLine("{\\"state\\":\\"missing\\"}"); }
"""
        source = (
            source.replace("$NAMESPACE", self.id)
            .replace("$LIBRARY", self.library)
            .replace("$TYPE", "GesturePatternMatcher" if recognition else "GestureGeometryPlanner")
            .replace(
                "$OPERATION",
                "using var matcher = new GesturePatternMatcher();"
                if recognition
                else "_ = GestureGeometryPlanner.PlanPattern([NaviApps.PointerGestures.Recognition.Direction.Right], 96, 64);",
            )
        )
        (probe / "Program.cs").write_text(source)
        load("dotnet").build_managed(
            self.dotnet,
            project_path,
            cwd=probe,
            env=env,
            nuget_config=work / "NuGet.Config",
            properties={"UseSharedCompilation": "false"},
        )
        assembly = release_assembly(project_path)
        output = assembly.parent
        empty = probe / "empty"
        empty.mkdir()
        working = probe / "working"
        working.mkdir()
        name = self.library + ".dll"
        native = package_output / name
        shutil.copy2(native, working / name)
        results = {}

        def execute(case, directory, program=output, resolver=None, expected=None, environment=env):
            command = [self.dotnet, str(program / assembly.name)] + (
                [str(resolver)] if resolver else []
            )
            process = subprocess.run(
                command, cwd=directory, env=environment, capture_output=True, text=True, check=True
            )
            value = json.loads(process.stdout)
            if expected is None:
                if value["state"] != "missing":
                    raise ValueError("Unexpected native loading from " + case + ": " + str(value))
            elif value["state"] != "loaded" or Path(value["path"]).resolve() != expected.resolve():
                raise ValueError(
                    "Native library was not loaded from its trusted location: " + str(value)
                )
            results[case] = value

        execute("missing", empty)
        execute("working-directory-rejected", working)
        path_env = dict(env, PATH=str(working) + os.pathsep + env.get("PATH", ""))
        execute("path-rejected", empty, environment=path_env)
        trusted = probe / "assembly-directory"
        shutil.copytree(output, trusted)
        shutil.copy2(native, trusted / name)
        execute("assembly-directory", working, program=trusted, expected=trusted / name)
        custom = probe / "host-resolver"
        custom.mkdir()
        shutil.copy2(native, custom / name)
        execute("host-resolver", working, resolver=custom / name, expected=custom / name)
        print(
            "Native loading passed missing/CWD/PATH rejection, trusted assembly placement and explicit host resolution."
        )
        return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "command",
        choices=[
            "check",
            "build",
            "verify",
            "test-native",
            "test-input",
            "pack",
            "check-package",
            "test-package",
        ],
    )
    parser.add_argument("--sdk", choices=KINDS)
    parser.add_argument("--rid", choices=(RID,), default=RID)
    parser.add_argument("--version")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--feed", type=Path)
    args = parser.parse_args()
    command = args.command
    if command == "test-input" and args.sdk == "rendering":
        parser.error("Input capture belongs to recognition")
    if command == "pack" and (not args.version or not args.output):
        parser.error("--version and --output are required")
    if command in ("check-package", "test-package") and (not args.version or not args.feed):
        parser.error("--version and --feed are required")
    selected = (args.sdk,) if args.sdk else (("recognition",) if command == "test-input" else KINDS)
    root = Path(__file__).resolve().parents[1]
    try:
        if command in ("check-package", "test-package"):
            consume_windows_candidates(
                root,
                args.version,
                args.feed,
                kinds=selected,
                env=sdk_environment(),
                dotnet=None,
                execute=command == "test-package",
            )
            return
        c_headers.prepare_generated(root, product=selected[0] if len(selected) == 1 else None)
        if command == "check":
            # The source Rendering project already includes Recognition.
            sdk = WindowsSDK(root, args.sdk or "rendering")
            sdk.check([PackageLayout(root, kind) for kind in selected])
            return
        if command == "pack":
            env = sdk_environment()
            dotnet = env.get("DOTNET_BIN") or shutil.which("dotnet") or "dotnet"
            pack_candidates(
                root, (RID,), args.version, args.output, kinds=selected, env=env, dotnet=dotnet
            )
            return
        env = host = tools = dotnet = None
        if command in ("build", "test-native", "test-input"):
            env, host, tools, dotnet = prepare_windows(
                root, msvc=True, managed=command == "test-input"
            )
        for kind in selected:
            sdk = WindowsSDK(root, kind, env=env, dotnet=dotnet)
            if command == "build":
                sdk.build(host, tools)
            elif command == "verify":
                sdk.verify()
            elif command == "test-native":
                sdk.test_native(host, tools)
            else:
                sdk.test_input(host)
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, str(error) + "\n")


if __name__ == "__main__":
    main()
