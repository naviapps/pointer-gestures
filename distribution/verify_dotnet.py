#!/usr/bin/env python3
"""Run the .NET interop checks against Rust builds or verified macOS frameworks."""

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
from sdk_tooling.artifacts import stage_native
from sdk_tooling.dotnet import build_managed, subprocess_environment
from sdk_tooling.workspaces import temporary_workspace
from sdk_tooling.xcframework import xcframeworks

from distribution.abi_layout import report_layout
from distribution.dotnet_fixture import console_project, release_assembly, run_fixture
from distribution.nuget import macos_asset
from distribution.package_layout import DOTNET_README, KINDS, PackageLayout

MANAGED_PROPERTIES = {"UseSharedCompilation": "false"}


def build_binding_tests(root, dotnet, env):
    """Restore, check and build the SDK solution."""
    directory = root / "bindings/dotnet"
    build_managed(
        dotnet,
        directory / "NaviApps.PointerGestures.slnx",
        cwd=root,
        env=env,
        properties=MANAGED_PROPERTIES,
        nuget_config=directory / "NuGet.Config",
        style_projects=tuple(PackageLayout(root, kind).tests for kind in KINDS),
        batch_style=True,
    )


def stage_frameworks(root, destination):
    for product in xcframeworks(root).values():
        source, name = macos_asset(product)
        source = source.resolve(strict=True)
        receipt = json.loads(product.receipt.read_text())
        digest = receipt["outputs"][source.relative_to(root).as_posix()]
        if not isinstance(digest, str):
            raise ValueError(f"Missing verified checksum for {name}")
        stage_native(source, destination / name, expected_sha256=digest)


def build_native(root, native, layouts, env):
    host = subprocess.check_output(["rustc", "--version", "--verbose"], env=env, text=True)
    host = next(
        line.removeprefix("host: ") for line in host.splitlines() if line.startswith("host: ")
    )
    target = env.get("CARGO_BUILD_TARGET")
    if target and target != host:
        raise SystemExit(
            "Runtime interop checks require host-native artifacts, not a cross target."
        )
    if sys.platform != "win32":
        c_headers.prepare_generated(root, env=env)
    subprocess.run(
        [
            "cargo",
            "build",
            *[value for sdk in layouts for value in ("-p", sdk.package)],
            "--release",
            "--locked",
            "--offline",
        ],
        cwd=root,
        env=env,
        check=True,
    )
    return native / target / "release" if target else native / "release"


def verify_bindings(root, dotnet, layouts, env, work, library_dir):
    libraries = ()
    if sys.platform == "win32":
        libraries = tuple(library_dir / sdk.native_filename(windows=True) for sdk in layouts)
    else:
        search = "DYLD_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
        env[search] = os.pathsep.join(filter(None, (str(library_dir), env.get(search))))

    def execute(project, *arguments):
        run_fixture(
            dotnet,
            release_assembly(project),
            cwd=project.parent,
            env=env,
            libraries=libraries,
            arguments=arguments,
        )

    build_binding_tests(root, dotnet, env)
    for sdk in layouts:
        if sys.platform == "win32":
            execute(sdk.tests)
        else:
            compiler = ["xcrun", "clang"] if sys.platform == "darwin" else ["cc"]
            with temporary_workspace(work, prefix="abi-layout-") as abi_work:
                layout = report_layout(sdk.ffi, abi_work, compiler=compiler, env=env)
                execute(sdk.tests, "--abi-layout", layout)
    examples = re.findall(r"```csharp\n(.*?)\n```", (root / DOTNET_README).read_text(), re.S)
    if not examples:
        raise SystemExit(f"{DOTNET_README} must contain a runnable C# example.")
    # The SDK source graph was restored, checked and built above. Keep each
    # snippet's own compile and style checks using those same SDK assemblies.
    assemblies = [release_assembly(sdk.project) for sdk in layouts]
    for assembly in assemblies:
        if not assembly.is_file():
            raise FileNotFoundError(f"Missing checked SDK assembly: {assembly}")
    for index, source in enumerate(examples, 1):
        with temporary_workspace(work, prefix="readme-") as example_work:
            project = console_project(references=assemblies)
            example = example_work / "Example.csproj"
            ET.ElementTree(project).write(example, encoding="utf-8")
            (example_work / "Program.cs").write_text(source + "\n")
            build_managed(
                dotnet,
                example,
                cwd=example_work,
                env=env,
                nuget_config=root / "bindings/dotnet/NuGet.Config",
                properties=MANAGED_PROPERTIES,
                verify_style=True,
            )
            execute(example)
        print("README C# example " + str(index) + " passed.")


def main(*, verified_frameworks=False):
    root = Path(__file__).resolve().parents[1]
    dotnet = os.environ.get("DOTNET_BIN") or shutil.which("dotnet")
    if not dotnet:
        raise SystemExit("Install a .NET 10 SDK or set DOTNET_BIN to its executable.")
    native = root / ".native-build/dotnet"
    native.mkdir(parents=True, exist_ok=True)
    env = dict(
        subprocess_environment(),
        RUSTUP_AUTO_INSTALL="0",
        CARGO_TARGET_DIR=str(native),
        CARGO_NET_GIT_FETCH_WITH_CLI="true",
        DOTNET_CLI_UI_LANGUAGE="en",
        CARGO_PROFILE_RELEASE_STRIP="none",
    )
    layouts = [PackageLayout(root, kind) for kind in KINDS]
    with temporary_workspace(native, prefix="interop-") as work:
        if verified_frameworks:
            if sys.platform != "darwin":
                raise SystemExit("Verified XCFramework interop requires macOS.")
            stage_frameworks(root, work)
            env.pop("DYLD_LIBRARY_PATH", None)
            library_dir = work
        else:
            library_dir = build_native(root, native, layouts, env)
        verify_bindings(root, dotnet, layouts, env, work, library_dir)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--verified-frameworks",
        action="store_true",
        help="Use frameworks and headers verified by check-native in the same Make invocation",
    )
    main(verified_frameworks=parser.parse_args().verified_frameworks)
