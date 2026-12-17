"""Compare a committed Web SDK build across independent source paths."""

import argparse
import hashlib
import json
import subprocess
import tarfile
import tempfile
from pathlib import Path

from sdk_tooling import vm_environment as vm
from sdk_tooling.adapters import python_command
from sdk_tooling.git_context import repository_environment

from distribution.npm_package import PROVENANCE, build, package_verifier, verifier_source_hashes
from distribution.source_identity import source_identity
from distribution.verify_web_browser import evidence_paths
from distribution.verify_web_browser import main as verify_browser


def check(root, revision, *, reproduce_only=False, artifacts=None):
    temporary_root = None
    if not reproduce_only:
        temporary_root, artifacts = evidence_paths(root, artifacts)
    env = dict(repository_environment(), GIT_NO_LAZY_FETCH="1", GIT_NO_REPLACE_OBJECTS="1")
    # Build subprocesses do not inherit a caller's jobserver descriptors.
    for name in ("CARGO_MAKEFLAGS", "MAKEFLAGS", "MFLAGS"):
        env.pop(name, None)
    vm.set_value(env, vm.Variable.SOURCE_COMMIT, revision)
    vm.set_value(env, vm.Variable.SOURCE_FINGERPRINT, None)
    with tempfile.TemporaryDirectory(
        dir=temporary_root, prefix="pointer-web-reproducibility-"
    ) as temporary:
        scratch = Path(temporary)
        archive = scratch / "source.tar"
        with archive.open("wb") as output:
            subprocess.run(
                ["git", "archive", "--format=tar", revision],
                cwd=root,
                env=env,
                stdout=output,
                check=True,
            )

        source = scratch / "sdk"
        other = scratch / "nested path with spaces" / "pointer-gestures"
        for snapshot_root in (source, other):
            with tarfile.open(archive) as snapshot:
                snapshot.extractall(snapshot_root, filter="data")
        command = python_command(
            source, "-m", "distribution.verify_web_reproducibility", "--compare-snapshots", other
        )
        if reproduce_only:
            command.append("--reproduce-only")
        else:
            command.extend(("--artifacts", artifacts or scratch / "evidence"))
        subprocess.run(command, cwd=source, env=env, check=True)


def compare_snapshots(source, other, *, reproduce_only, artifacts):
    revision, _ = source_identity(source)
    verifier_inputs = verifier_source_hashes(source)
    verifier = package_verifier(source)
    if (
        verifier_source_hashes(source) != verifier_inputs
        or verifier_source_hashes(other) != verifier_inputs
    ):
        raise SystemExit("Web SDK verifier inputs differ across source snapshots.")
    package = source / ".web-build/package"
    other_package = other / ".web-build/package"
    build(source, package, verifier=verifier)
    build(other, other_package, verifier=verifier)
    # Both builds verified their exact payload against this manifest during publication.
    first = (package / PROVENANCE).read_bytes()
    second = (other_package / PROVENANCE).read_bytes()
    outputs = json.loads(first)["outputs"]
    if first != second:
        other_outputs = json.loads(second)["outputs"]
        different = sorted(
            name
            for name in outputs.keys() | other_outputs.keys()
            if outputs.get(name) != other_outputs.get(name)
        )
        raise SystemExit(
            "Web SDK files differ across source paths: " + ", ".join([*different, PROVENANCE])
        )
    wasm = outputs["pointer_gestures_wasm_bg.wasm"]
    print(
        f"Web SDK {revision} reproduced all {len(outputs) + 1} package files. Wasm SHA-256 {wasm}",
        flush=True,
    )
    if not reproduce_only:
        subprocess.run(
            ["node", "distribution/verify_web_consumer.mjs", "--binding-tests", package],
            cwd=source,
            check=True,
        )
        verify_browser(
            [
                "--package",
                str(package),
                "--provenance-sha256",
                hashlib.sha256(first).hexdigest(),
                "--artifacts",
                str(artifacts),
            ],
            verifier=verifier,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reproduce-only", action="store_true", help="Skip the Web consumers")
    parser.add_argument("--compare-snapshots", type=Path, help=argparse.SUPPRESS)
    parser.add_argument(
        "--artifacts", type=Path, help="Retain browser evidence outside the repository"
    )
    args = parser.parse_args()
    if args.artifacts is not None and args.reproduce_only:
        parser.error("--artifacts requires the browser consumer")
    root = Path(__file__).resolve().parents[1]
    if args.compare_snapshots is not None:
        compare_snapshots(
            root,
            args.compare_snapshots,
            reproduce_only=args.reproduce_only,
            artifacts=args.artifacts,
        )
        return
    revision, _ = source_identity(root, allow_captured=False)
    check(root, revision, reproduce_only=args.reproduce_only, artifacts=args.artifacts)


if __name__ == "__main__":
    main()
