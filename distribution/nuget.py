#!/usr/bin/env python3
"""Pack verified native assets and run clean .NET package consumers."""

import argparse
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from contextlib import contextmanager
from pathlib import Path

from sdk_tooling import c_headers
from sdk_tooling.adapters import load
from sdk_tooling.artifacts import file_sha256
from sdk_tooling.dotnet import build_managed, subprocess_environment
from sdk_tooling.xcframework import xcframeworks

from .dotnet_fixture import TARGET_FRAMEWORK, console_project, release_assembly
from .package_layout import KINDS, PackageLayout, packaged_files

MACOS_RIDS = ("osx-arm64", "osx-x64")
LOCAL_VERSION = re.compile(r"\d+\.\d+\.\d+-[0-9A-Za-z][0-9A-Za-z.-]*")


@contextmanager
def candidate_feed(root, output, version, kinds):
    """Build the complete selection before adding new packages to the feed."""
    if not LOCAL_VERSION.fullmatch(version):
        raise ValueError("Local candidates require an explicit prerelease version")
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    candidates = [
        output / f"{PackageLayout(root, kind).managed_id}.{version}.nupkg" for kind in kinds
    ]
    if any(candidate.exists() or candidate.is_symlink() for candidate in candidates):
        raise ValueError("Choose a new candidate version; existing packages are immutable")
    with tempfile.TemporaryDirectory(dir=output, prefix="package-stage-") as temporary:
        stage = Path(temporary)
        yield stage
        packages = [(stage / candidate.name, candidate) for candidate in candidates]
        if any(not staged.is_file() or staged.is_symlink() for staged, _ in packages):
            raise ValueError("Missing staged package in the selected candidate set")
        linked = []
        try:
            for staged, candidate in packages:
                # Record the attempt before linking so interruption can still undo it.
                linked.append((staged, candidate))
                candidate.hardlink_to(staged)
        except BaseException as error:
            for staged, candidate in reversed(linked):
                try:
                    if not candidate.is_symlink() and candidate.samefile(staged):
                        candidate.unlink()
                except FileNotFoundError:
                    pass
                except OSError as cleanup_error:
                    error.add_note(
                        f"Could not remove incomplete candidate {candidate}: {cleanup_error}"
                    )
            raise
    for candidate in candidates:
        print(f"Local candidate: {candidate}. Run the execution checks for each selected runtime.")


class NuGetSDK:
    def __init__(self, root, kind, env, dotnet, report_dir):
        self.root = root
        self.layout = PackageLayout(root, kind)
        self.id = self.layout.managed_id
        self.env = env
        self.dotnet = dotnet
        self.report_dir = report_dir

    def stage_package(self, version, stage, assets):
        candidate = stage / f"{self.id}.{version}.nupkg"
        package_inputs = stage / "package-inputs"
        runtime_files = {
            f"runtimes/{rid}/native/{name}": path for rid, (path, name) in assets.items()
        }
        artifacts = load("artifacts")
        staged_sources, checksums = {}, {}
        for member, source in runtime_files.items():
            staged = package_inputs / self.layout.kind / member.removeprefix("runtimes/")
            if source in staged_sources:
                snapshot, checksum = staged_sources[source]
                staged.parent.mkdir(parents=True, exist_ok=True)
                try:
                    staged.hardlink_to(snapshot)
                except OSError:
                    # Reserve the private path before the shared copy replaces it.
                    staged.touch(exist_ok=False)
                    if artifacts.stage_file(snapshot, staged) != checksum:
                        raise ValueError("Staged native library changed during packaging") from None
            else:
                checksum = artifacts.stage_file(source, staged)
                staged_sources[source] = staged, checksum
            checksums[member] = checksum
        load("dotnet").pack_project(
            self.dotnet,
            self.layout.project,
            output=stage,
            env=self.env,
            cwd=self.root,
            nuget_config=self.root / "bindings/dotnet/NuGet.Config",
            properties={
                "UseSharedCompilation": "false",
                "Version": version,
                "NativePackageRoot": str(package_inputs),
            },
        )
        with zipfile.ZipFile(candidate) as package:
            library = f"lib/{TARGET_FRAMEWORK}/{self.id}"
            if library + ".dll" not in package.namelist():
                raise ValueError("Missing managed assembly")
            documentation = ET.fromstring(package.read(library + ".xml"))
            if documentation.findtext("assembly/name") != self.id or not documentation.findall(
                "members/member"
            ):
                raise ValueError("Missing or mismatched XML API documentation")
        load("nuget").audit_package(
            candidate,
            expected_files=packaged_files(self.root),
            expected_sha256=checksums,
            runtime_files=runtime_files,
        )

    def package_consumer(self, rid, version, feed, *, execute, probe=None, evidence=None):
        # A fresh restore proves the package works without sibling projects, source builds or global caches.
        feed = feed.resolve()
        candidate = feed / (self.id + "." + version + ".nupkg")
        package_hash = file_sha256(candidate)
        self.report_dir.mkdir(parents=True, exist_ok=True)
        with load("workspaces").temporary_workspace(None, prefix="pointer-package-") as work:
            # The consumer starts outside the SDK checkout; retain its exact .NET SDK selection.
            shutil.copyfile(self.root / "global.json", work / "global.json")
            project = console_project(RuntimeIdentifier=rid, SelfContained="false")
            ET.SubElement(
                ET.SubElement(project, "ItemGroup"),
                "PackageReference",
                Include=self.id,
                Version=version,
            )
            project_path = work / "Consumer.csproj"
            ET.ElementTree(project).write(project_path, encoding="utf-8")
            shutil.copyfile(self.layout.nuget_consumer, work / "Program.cs")
            config = ET.Element("configuration")
            feeds = ET.SubElement(config, "packageSources")
            ET.SubElement(feeds, "clear")
            ET.SubElement(feeds, "add", key="local", value=str(feed))
            config_path = work / "NuGet.Config"
            ET.ElementTree(config).write(config_path, encoding="utf-8")
            env = self.env.copy()
            env["NUGET_PACKAGES"] = str(work / "packages")
            if rid.startswith("osx-"):
                env = {key: value for key, value in env.items() if not key.startswith("DYLD_")}
            env["PATH"] = os.pathsep.join(
                p for p in env.get("PATH", "").split(os.pathsep) if ".native-build" not in p
            )
            build_managed(
                self.dotnet,
                project_path,
                cwd=work,
                env=env,
                nuget_config=config_path,
                properties={"UseSharedCompilation": "false"},
            )
            restored = {}
            assets = json.loads((work / "obj/project.assets.json").read_text())
            assembly = release_assembly(project_path, rid=rid)
            output = assembly.parent
            expected = self.layout.installed_packages
            for identity, library in assets["libraries"].items():
                if library["type"] != "package":
                    raise ValueError("Consumer resolved a source project instead of a package")
                name, resolved_version = identity.rsplit("/", 1)
                if name not in expected:
                    raise ValueError("Unexpected package in the dependency closure: " + name)
                if resolved_version != version:
                    raise ValueError("Consumer resolved a different package version: " + identity)
                package = feed / (name + "." + resolved_version + ".nupkg")
                installed = Path(env["NUGET_PACKAGES"]) / library["path"]
                cached = installed / (name.lower() + "." + resolved_version + ".nupkg")
                restored_hash = file_sha256(cached)
                expected_hash = package_hash if package == candidate else file_sha256(package)
                if restored_hash != expected_hash:
                    raise ValueError(
                        "Installed package differs from the local candidate: " + identity
                    )
                restored[identity] = restored_hash
                with zipfile.ZipFile(cached) as archive:
                    documentation = f"lib/{TARGET_FRAMEWORK}/{name}.xml"
                    if (installed / documentation).read_bytes() != archive.read(documentation):
                        raise ValueError("Installed API documentation differs from the package")
                    filename = expected[name].native_filename(windows=rid.startswith("win-"))
                    member = f"runtimes/{rid}/native/{filename}"
                    library = output / filename
                    if library.read_bytes() != archive.read(member):
                        raise ValueError("Selected native asset differs from the package")
                    if rid.startswith("win-"):
                        from .windows_sdk import (
                            MACHINE,
                            inspect_pe,
                            public_exports,
                        )

                        windows_members = [
                            item.filename
                            for item in archive.infolist()
                            if item.filename.startswith("runtimes/win") and not item.is_dir()
                        ]
                        if windows_members != [member]:
                            raise ValueError(
                                "Windows packages require exactly one x64 native library"
                            )
                        inspect_pe(library, MACHINE, public_exports(expected[name]))
            if {identity.rsplit("/", 1)[0] for identity in restored} != expected.keys():
                raise ValueError(
                    "Installed package dependency closure differs from the SDK contract"
                )
            loading = None
            if execute:
                subprocess.run([self.dotnet, str(assembly)], cwd=work, env=env, check=True)
                if probe:
                    loading = probe(work, output, env)
        if file_sha256(candidate) != package_hash:
            raise ValueError("Package changed during validation")
        receipt = "package-check-" if execute else "package-build-check-"
        (self.report_dir / (receipt + rid + ".json")).write_text(
            json.dumps(
                {
                    "rid": rid,
                    "package": candidate.name,
                    "sha256": package_hash,
                    "restoredPackages": restored,
                    "testSource": file_sha256(self.layout.nuget_consumer),
                    ("windowsExecuted" if rid.startswith("win-") else "macOSExecuted"): execute,
                    "nativeLoading": loading,
                    **(evidence or {}),
                    "result": "passed",
                },
                indent=2,
            )
            + "\n"
        )
        print(
            "Clean package "
            + ("execution" if execute else "restore/build and asset selection")
            + " passed for "
            + rid
            + "."
            + (
                " Input hooks and drawing remain host-adapter checks."
                if execute
                else " No native code was executed."
            )
        )


def macos_asset(native):
    library = (
        native.artifact / "macos-arm64_x86_64" / (native.module + ".framework") / native.module
    )
    return library, f"lib{native.library}.dylib"


def require_macos_host(rid, dotnet, env):
    architecture = "arm64" if rid == "osx-arm64" else "x86_64"
    if sys.platform != "darwin" or platform.machine() != architecture:
        raise ValueError("Run package tests on the matching native macOS architecture")
    translated = subprocess.run(
        ["sysctl", "-in", "sysctl.proc_translated"], text=True, capture_output=True
    )
    if translated.stdout.strip() == "1":
        raise ValueError("Rosetta is separate from native package execution")
    info = subprocess.check_output([dotnet, "--info"], env=env, text=True)
    if not re.search(r"Architecture:\s+" + rid.removeprefix("osx-") + r"\b", info):
        raise ValueError("Select the target-native .NET SDK using DOTNET_BIN")


def pack_candidates(root, rids, version, output, *, kinds, env, dotnet):
    """Pack verified runtimes after C declarations have been prepared."""
    from .windows_sdk import RID, WindowsSDK

    macos = tuple(rid for rid in rids if rid in MACOS_RIDS)
    with candidate_feed(root, output, version, kinds) as stage:
        products = xcframeworks(root) if macos else {}
        for kind in kinds:
            assets = {}
            if macos:
                native = products[kind]
                native.verify(inspect_native=sys.platform == "darwin")
                assets = dict.fromkeys(macos, macos_asset(native))
            if RID in rids:
                assets[RID] = WindowsSDK(root, kind, env=env, dotnet=dotnet).native_asset()
            NuGetSDK(root, kind, env, dotnet, None).stage_package(version, stage, assets)


def consume_macos_candidates(root, rid, version, feed, *, kinds, env, dotnet, execute):
    for kind in kinds:
        sdk = NuGetSDK(root, kind, env, dotnet, root / ".native-build/macos" / kind)
        sdk.package_consumer(rid, version, feed, execute=execute)


def consume_windows_candidates(root, version, feed, *, kinds, env, dotnet, execute):
    from .windows_sdk import WindowsSDK, prepare_windows

    host = None
    if execute:
        env, host, _, dotnet = prepare_windows(root, env=env)
    # Inspect installed exports against declarations, including Rendering's dependency.
    product = "recognition" if kinds == ("recognition",) else None
    c_headers.prepare_generated(root, env=env, product=product)
    for kind in kinds:
        sdk = WindowsSDK(root, kind, env=env, dotnet=dotnet)
        if execute:
            sdk.test_package(host, version, feed)
        else:
            sdk.check_package(version, feed)


def main():
    from .windows_sdk import RID

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("pack", "check-package", "test-package"))
    parser.add_argument("--sdk", choices=KINDS)
    parser.add_argument("--rid", action="append", choices=(*MACOS_RIDS, RID), required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--feed", type=Path)
    args = parser.parse_args()
    rids = tuple(dict.fromkeys(args.rid))
    if args.command == "pack":
        if not args.output or args.feed:
            parser.error("Packing requires --output")
    elif len(rids) != 1 or not args.feed or args.output:
        parser.error("Checking a package requires one --rid and --feed")
    if not LOCAL_VERSION.fullmatch(args.version):
        parser.error("Local candidates require an explicit prerelease version")
    root = Path(__file__).resolve().parents[1]
    env = dict(subprocess_environment(), DOTNET_CLI_UI_LANGUAGE="en")
    dotnet = env.get("DOTNET_BIN") or shutil.which("dotnet") or "dotnet"
    try:
        selected = (args.sdk,) if args.sdk else KINDS
        if args.command == "pack":
            c_headers.prepare_generated(root, env=env, product=args.sdk)
            pack_candidates(
                root, rids, args.version, args.output, kinds=selected, env=env, dotnet=dotnet
            )
            return
        execute = args.command == "test-package"
        if rids[0] in MACOS_RIDS:
            if execute:
                require_macos_host(rids[0], dotnet, env)
            consume_macos_candidates(
                root,
                rids[0],
                args.version,
                args.feed,
                kinds=selected,
                env=env,
                dotnet=dotnet,
                execute=execute,
            )
        else:
            consume_windows_candidates(
                root,
                args.version,
                args.feed,
                kinds=selected,
                env=env,
                dotnet=dotnet,
                execute=execute,
            )
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        parser.exit(1, str(error) + "\n")


if __name__ == "__main__":
    main()
