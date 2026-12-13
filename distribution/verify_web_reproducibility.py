"""Compare a committed Web SDK build across independent source paths."""

import argparse
import hashlib
import json
import os
import subprocess
import tarfile
import tempfile
from pathlib import Path

from sdk_tooling import vm_environment as vm
from sdk_tooling.adapters import python_command

from distribution.npm_package import PROVENANCE
from distribution.verify_web_browser import evidence_paths


def check(root, revision, *, with_consumers=False, artifacts=None):
    temporary_root = None
    if with_consumers:
        temporary_root, artifacts = evidence_paths(root, artifacts)
    env = dict(os.environ, GIT_NO_LAZY_FETCH="1")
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
            # Neither Web build uses the tracked macOS frameworks or their receipts.
            subprocess.run(
                [
                    "git",
                    "archive",
                    "--format=tar",
                    revision,
                    "--",
                    ".",
                    ":(top,exclude,literal)Artifacts",
                ],
                cwd=root,
                env=env,
                stdout=output,
                check=True,
            )

        def build_at(source):
            with tarfile.open(archive) as snapshot:
                snapshot.extractall(source, filter="data")
            subprocess.run(
                python_command(source, "-m", "distribution.npm_package"),
                cwd=source,
                env=env,
                check=True,
            )
            return source / ".web-build/package"

        source = scratch / "sdk"
        package = build_at(source)
        # Each build verified its exact payload against this manifest before publication.
        first = (package / PROVENANCE).read_bytes()
        other_package = build_at(scratch / "nested path with spaces" / "pointer-gestures")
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
        if with_consumers:
            subprocess.run(
                ["node", "distribution/verify_web_consumer.mjs", "--binding-tests", package],
                cwd=source,
                check=True,
            )
            subprocess.run(
                python_command(
                    source,
                    "-m",
                    "distribution.verify_web_browser",
                    "--package",
                    package,
                    "--provenance-sha256",
                    hashlib.sha256(first).hexdigest(),
                    *(["--artifacts", artifacts] if artifacts is not None else []),
                ),
                cwd=source,
                env=env,
                check=True,
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prepare-tools", action="store_true", help="Use the pinned Web tools")
    parser.add_argument("--with-consumers", action="store_true", help="Test the matched package")
    parser.add_argument(
        "--artifacts", type=Path, help="Browser evidence path outside the repository"
    )
    args = parser.parse_args()
    if args.artifacts is not None and not args.with_consumers:
        parser.error("--artifacts requires --with-consumers")
    root = Path(__file__).resolve().parents[1]
    if args.prepare_tools:
        options = ["--with-consumers"] if args.with_consumers else []
        if args.artifacts is not None:
            options.extend(("--artifacts", str(args.artifacts)))
        command = python_command(root, "-m", "distribution.verify_web_reproducibility", *options)
        os.execvp("mise", ["mise", "run", "_with-web-tools", "--", *command])
    if args.with_consumers:
        subprocess.run(["mise", "run", "--skip-tools", "check-web-source"], cwd=root, check=True)
        subprocess.run(
            ["node", "--test", "distribution/tests/web_package.test.mjs"], cwd=root, check=True
        )
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    check(root, revision, with_consumers=args.with_consumers, artifacts=args.artifacts)


if __name__ == "__main__":
    main()
