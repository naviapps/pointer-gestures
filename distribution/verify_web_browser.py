"""Select the pinned, isolated Node runtime for browser acceptance."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path

from distribution.source_identity import source_identity


def evidence_paths(root, artifacts):
    temporary = Path(os.environ.get("RUNNER_TEMP") or tempfile.gettempdir())
    if not temporary.is_absolute() or (artifacts is not None and not artifacts.is_absolute()):
        raise ValueError("Expected absolute temporary and evidence paths")
    temporary = temporary.resolve()
    artifacts = artifacts.resolve() if artifacts is not None else None
    if temporary.is_relative_to(root) or (artifacts is not None and artifacts.is_relative_to(root)):
        raise ValueError("Expected temporary and evidence paths outside source")
    return temporary, artifacts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifacts", type=Path, help="Absolute evidence path outside source")
    parser.add_argument(
        "--package", type=Path, help="Generated package (default: .web-build/package)"
    )
    parser.add_argument("--source-revision", help="Commit of a previously verified SDK package")
    parser.add_argument("--provenance-sha256", help="Expected SHA-256 of the package provenance")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    temporary, artifacts = evidence_paths(root, args.artifacts)
    package = (args.package or root / ".web-build/package").resolve(strict=True)
    if temporary.is_relative_to(package) or (
        artifacts is not None and artifacts.is_relative_to(package)
    ):
        parser.error("Expected temporary and evidence paths outside the SDK package")
    source = (
        subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
        if (root / ".git").exists()
        else source_identity(root)[0]
    )
    if source != os.environ.get("GITHUB_SHA", source):
        parser.error("Checkout differs from Actions source")

    node, npm = shutil.which("node"), shutil.which("npm")
    if not node or not npm:
        parser.error("Run with the Node and npm versions selected by mise")
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith(("NPM_", "npm_", "NODE_", "PLAYWRIGHT_", "DYLD_"))
    }
    env["PATH"] = f"{Path(node).parent}:/usr/bin:/bin:/usr/sbin:/sbin"
    node_pin = tomllib.loads((root / "mise.toml").read_text())["vars"]["web_node_version"]
    command = [
        node,
        str(root / "distribution/run_browser_acceptance.mjs"),
        json.dumps(
            {
                "packageDirectory": str(package),
                "temporary": str(temporary),
                "source": source,
                "nodePin": node_pin,
                "npm": npm,
                "expected": args.source_revision or source,
                "digest": args.provenance_sha256,
                "artifacts": str(artifacts) if artifacts is not None else None,
            }
        ),
    ]
    os.execve(node, command, env)


if __name__ == "__main__":
    main()
