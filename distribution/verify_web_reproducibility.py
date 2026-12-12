"""Compare a committed Web SDK build across independent source paths."""

import argparse
import os
import subprocess
import tarfile
import tempfile
from pathlib import Path

from sdk_tooling import vm_environment as vm
from sdk_tooling.adapters import python_command

from distribution.npm_package import checksum_entries


def check_browser_sources(root, revision):
    browser_sources = [
        "mise.toml",
        "distribution/npm_package.py",
        "distribution/verify_web_browser.py",
        "distribution/install_web_consumer.mjs",
        "distribution/run_browser_acceptance.mjs",
        "fixtures/acceptance/browser",
    ]
    if subprocess.run(
        ["git", "diff", "--quiet", revision, "--", *browser_sources], cwd=root
    ).returncode:
        raise SystemExit("Browser fixture sources differ from the committed Web SDK check.")


def check(root, revision, *, with_consumers=False, artifacts=None):
    if with_consumers:
        # Reject known fixture drift before starting two independent builds.
        check_browser_sources(root, revision)
    env = dict(os.environ, GIT_NO_LAZY_FETCH="1")
    # The tooling launcher does not forward Make's jobserver descriptors.
    for name in ("CARGO_MAKEFLAGS", "MAKEFLAGS", "MFLAGS"):
        env.pop(name, None)
    vm.set_value(env, vm.Variable.SOURCE_COMMIT, revision)
    vm.set_value(env, vm.Variable.SOURCE_FINGERPRINT, None)
    with tempfile.TemporaryDirectory(prefix="pointer-web-reproducibility-") as temporary:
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
        # Both builds checked every file against this manifest in their private
        # outputs. It includes provenance and is compared byte for byte.
        first = (package / "SHA256SUMS").read_bytes()
        other_package = build_at(scratch / "nested path with spaces" / "pointer-gestures")
        second = (other_package / "SHA256SUMS").read_bytes()
        checksums = checksum_entries(first.decode())
        if first != second:
            other_checksums = checksum_entries(second.decode())
            different = sorted(
                name
                for name in checksums.keys() | other_checksums.keys()
                if checksums.get(name) != other_checksums.get(name)
            )
            raise SystemExit(
                "Web SDK files differ across source paths: " + ", ".join([*different, "SHA256SUMS"])
            )
        wasm = checksums["pointer_gestures_wasm_bg.wasm"]
        print(
            f"Web SDK {revision} reproduced all {len(checksums) + 1} package files. Wasm SHA-256 {wasm}",
            flush=True,
        )
        if with_consumers:
            subprocess.run(
                ["node", "distribution/verify_web_consumer.mjs", "--binding-tests", package],
                cwd=source,
                check=True,
            )
            # The working tree may have changed while the package was built.
            check_browser_sources(root, revision)
            subprocess.run(
                python_command(
                    root,
                    "-m",
                    "distribution.verify_web_browser",
                    "--package",
                    package,
                    "--provenance-sha256",
                    checksums["provenance.json"],
                    *(["--artifacts", artifacts] if artifacts is not None else []),
                ),
                cwd=root,
                check=True,
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--with-consumers", action="store_true", help="Test the matched package")
    parser.add_argument(
        "--artifacts", type=Path, help="Browser evidence path outside the repository"
    )
    args = parser.parse_args()
    if args.artifacts is not None and not args.with_consumers:
        parser.error("--artifacts requires --with-consumers")
    root = Path(__file__).resolve().parents[1]
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    check(root, revision, with_consumers=args.with_consumers, artifacts=args.artifacts)


if __name__ == "__main__":
    main()
