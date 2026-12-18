"""Accept Pointer Gestures on a native Windows host using the x64 Rust target."""

import argparse
import os
import sys
from pathlib import Path

from sdk_tooling import artifacts, vm_environment
from sdk_tooling.adapters import tooling_command
from sdk_tooling.distribution import ordinary_file
from sdk_tooling.windows_acceptance import TARGET
from sdk_tooling.windows_rust_acceptance import FixtureInventory, RustAcceptance, fixture_executable
from sdk_tooling.workspaces import temporary_workspace

ROOT = Path(__file__).resolve().parents[1]
RECEIPT = "pointer-gestures-windows.json"


def workspace_inputs(root):
    paths = [root / name for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml")]
    for source in (root / "crates", root / "bindings/web/rust"):
        for directory, subdirectories, filenames in source.walk():
            subdirectories[:] = [name for name in subdirectories if name != "target"]
            paths.extend(directory / name for name in filenames)
    return artifacts.hashes((ordinary_file(root, path.relative_to(root)) for path in paths), root)


def desktop_probes(acceptance, target, verify_sources):
    probes = (
        ("pointer-gesture-recognition-windows", "desktop_probe", ()),
        ("pointer-gesture-rendering-windows", "desktop_overlay_probe", ("--owned-desktop",)),
    )
    examples = target / TARGET / "release/examples"
    for package, example, _ in probes:
        acceptance.build("--release", "--package", package, "--example", example, target_dir=target)
    programs = tuple(fixture_executable(examples, example + ".exe") for _, example, _ in probes)
    inventory = FixtureInventory(examples, programs)
    verify_sources()
    for program, (_, _, args) in zip(programs, probes, strict=True):
        acceptance.run(program, *args)
    inventory.verify_unchanged("Windows Rust desktop probe executables changed during acceptance")
    return {
        "desktopProbes": [example for _, example, _ in probes],
        "desktopExecutables": inventory.hashes,
    }


def accept(root, environment, *, desktop_input=False, workspace_only=False):
    hosted = environment.get("GITHUB_ACTIONS") == "true"
    if desktop_input and hosted:
        raise ValueError("Desktop probes require an owned isolated Windows desktop")
    captured = vm_environment.source_identity(environment)
    if workspace_only and (hosted or captured is None):
        raise ValueError(
            "Workspace-only acceptance requires a captured source with its fingerprint"
        )

    acceptance = RustAcceptance(root, environment)
    root = acceptance.root
    inputs = workspace_inputs(root)

    def verify_sources():
        message = "Pointer Gestures sources or tools changed during Windows acceptance"
        acceptance.verify_source(message)
        if workspace_inputs(root) != inputs:
            raise ValueError(message)

    acceptance.fetch()
    acceptance.check("--workspace")
    fields = {"rustInputs": inputs, "desktopProbes": []}
    with temporary_workspace(None, prefix="pointer-x64-") as work:
        consumer = work.resolve() / "consumer"
        consumer_files = None
        if not workspace_only:
            evidence = consumer / "rust-consumer.json"
            acceptance.run(
                *tooling_command(
                    "rust-c-consumers",
                    "--language",
                    "rust",
                    "--windows-architecture",
                    "x64",
                    "--revision",
                    acceptance.commit,
                    "--evidence",
                    evidence,
                    root=root,
                )
            )
            ordinary_file(consumer, evidence.name)
            consumer_files = artifacts.hashes(artifacts.files(consumer), consumer)
        if desktop_input:
            fields.update(desktop_probes(acceptance, work.resolve() / "target", verify_sources))
        verify_sources()
        output = acceptance.output("pointer-gestures-windows-")
        for name, digest in (consumer_files or {}).items():
            artifacts.stage_file(consumer / name, output / name, expected_sha256=digest)
        receipt = output / RECEIPT
        acceptance.write_receipt(receipt, fields | {"rustConsumer": consumer_files})
    print(f"Windows x64 Pointer Gestures Rust acceptance passed on {acceptance.host}.")
    print(f"Accepted Windows evidence: {receipt}")
    return receipt


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--desktop-input",
        action="store_true",
        help="Run the Rust input and overlay probes in an owned isolated Windows desktop",
    )
    parser.add_argument(
        "--workspace-only",
        action="store_true",
        help="Check captured workspace files without an independent Git consumer",
    )
    args = parser.parse_args(argv)
    if sys.platform != "win32":
        parser.error("Windows x64 acceptance requires Windows")
    accept(ROOT, os.environ, desktop_input=args.desktop_input, workspace_only=args.workspace_only)


if __name__ == "__main__":
    main()
