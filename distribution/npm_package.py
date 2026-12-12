"""Build or verify a source-pinned, self-contained browser SDK package."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path

from sdk_tooling.adapters import load
from sdk_tooling.artifacts import file_sha256

from distribution.source_identity import source_identity

PORTABLE_CRATES = ("recognition", "rendering")
RUST_SOURCE_TREES = {
    "bindings/web/rust/src": "src",
    **{f"crates/{kind}/src": f"portable/{kind}/src" for kind in PORTABLE_CRATES},
    "crates/rendering/benches": "portable/rendering/benches",
}
RUST_NOTICES = "ThirdParty/Rust"


def copied_files(directory):
    """Identify every ordinary file that a staged source tree contributes."""
    for path in (directory, *directory.rglob("*")):
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ValueError(f"Browser SDK input must be an ordinary file or directory: {path}")
        if path.is_file():
            yield path


def inputs(root):
    paths = [
        root / "Cargo.toml",
        root / "rust-toolchain.toml",
        root / "mise.toml",
        root / "LICENSE",
        root / "distribution/npm_package.py",
        root / "distribution/source_identity.py",
        root / "bindings/web/package.json",
        root / "bindings/web/tsconfig.json",
        root / "bindings/web/rust/Cargo.toml",
        root / "bindings/web/rust/Cargo.lock",
        root / "docs/WEB.md",
    ]
    paths.extend(root / "crates" / kind / "Cargo.toml" for kind in PORTABLE_CRATES)
    for name in (*RUST_SOURCE_TREES, RUST_NOTICES):
        paths.extend(copied_files(root / name))
    paths.extend((root / "bindings/web/src").glob("*"))
    tooling = load("artifacts")
    result = tooling.hashes(paths, root)
    # Keep the receipt's original input name for the local artifact helper.
    result["@sdk-tooling/artifacts.py"] = file_sha256(Path(tooling.__file__))
    return result


def package_hashes(directory):
    members = list(directory.rglob("*"))
    if any(path.is_symlink() for path in members):
        raise SystemExit("Browser SDK package contains a symlink.")
    return load("artifacts").hashes(
        [
            path
            for path in members
            if path.is_file()
            and path.relative_to(directory).as_posix() not in {"provenance.json", "SHA256SUMS"}
        ],
        directory,
    )


def checksum_entries(text):
    return {
        name: checksum for checksum, name in (line.split("  ", 1) for line in text.splitlines())
    }


def verify_package(directory, *, root=None, source_revision=None, provenance_sha256=None):
    provenance, checksums = directory / "provenance.json", directory / "SHA256SUMS"
    if provenance.is_symlink() or checksums.is_symlink():
        raise SystemExit("Browser SDK package contains a symlink.")
    data = provenance.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if provenance_sha256 and digest != provenance_sha256:
        raise SystemExit("SDK package provenance differs.")
    receipt = json.loads(data)
    if source_revision is not None and receipt["sourceRevision"] != source_revision:
        raise SystemExit("SDK package source differs.")
    if root is not None and receipt["inputs"] != inputs(root):
        raise SystemExit("Browser SDK sources changed; rebuild its package.")
    if receipt["outputs"] != package_hashes(directory):
        raise SystemExit("Browser SDK package bytes differ from provenance.")
    expected = {**receipt["outputs"], "provenance.json": digest}
    if checksum_entries(checksums.read_text()) != expected:
        raise SystemExit("Browser SDK checksums differ from the package.")
    if root is not None:
        print("Browser SDK package matches its source snapshot and exact artifact hashes.")
    return digest


def stage_workspace(root, workspace):
    """Make every compiled path dependency relative to the browser workspace root."""
    web = root / "bindings/web/rust"
    manifest = (web / "Cargo.toml").read_text()
    portable = workspace / "portable"
    for source, destination in RUST_SOURCE_TREES.items():
        shutil.copytree(root / source, workspace / destination)
    for kind in PORTABLE_CRATES:
        shutil.copyfile(root / "crates" / kind / "Cargo.toml", portable / kind / "Cargo.toml")
        manifest = manifest.replace(
            f'path = "../../../crates/{kind}"', f'path = "portable/{kind}"', 1
        )

    # Keep the portable manifests' inherited metadata and the browser's separate
    # dependency resolution. Workspace members would pull extra optional features
    # into the browser lockfile even when the browser does not build those features.
    native = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]
    package = "\n".join(f"{key} = {json.dumps(value)}" for key, value in native["package"].items())
    (portable / "Cargo.toml").write_text(
        "[workspace]\n"
        + f"members = {json.dumps(PORTABLE_CRATES)}\n"
        + f"resolver = {json.dumps(native['resolver'])}\n\n"
        + "[workspace.package]\n"
        + package
        + "\n"
    )
    excluded = [f"portable/{kind}" for kind in PORTABLE_CRATES]
    manifest = manifest.replace(
        "[workspace]\n", f"[workspace]\nexclude = {json.dumps(excluded)}\n", 1
    )
    staged = tomllib.loads(manifest)
    if staged["workspace"].get("exclude") != excluded or any(
        staged["dependencies"][f"pointer-gesture-{kind}"]["path"] != f"portable/{kind}"
        for kind in PORTABLE_CRATES
    ):
        raise ValueError("Browser manifest no longer describes the expected portable crate layout.")
    (workspace / "Cargo.toml").write_text(manifest)
    shutil.copyfile(web / "Cargo.lock", workspace / "Cargo.lock")


def compile_adapter(root, work, stage, compiler):
    """Emit the public module and declarations against the generated Wasm interface."""
    source = root / "bindings/web"
    adapter = work / "adapter"
    sources = adapter / "src"
    sources.mkdir(parents=True)
    shutil.copyfile(source / "src/index.ts", sources / "index.ts")
    shutil.copyfile(stage / "pointer_gestures_wasm.d.ts", sources / "pointer_gestures_wasm.d.ts")
    shutil.copyfile(source / "tsconfig.json", adapter / "tsconfig.json")
    subprocess.run(
        [compiler, "--project", "tsconfig.json", "--outDir", str(stage)],
        cwd=adapter,
        check=True,
    )


def wasm_bindgen_version(root):
    lock = tomllib.loads((root / "bindings/web/rust/Cargo.lock").read_text(encoding="utf-8"))
    versions = [entry["version"] for entry in lock["package"] if entry["name"] == "wasm-bindgen"]
    if len(versions) != 1:
        raise SystemExit("Lock exactly one wasm-bindgen version for the Web SDK.")
    return versions[0]


def build(root, directory):
    source_inputs = inputs(root)
    expected_compiler = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"][
        "channel"
    ]
    compiler = subprocess.check_output(["rustc", "--version"], text=True).strip()
    if not compiler.startswith("rustc " + expected_compiler + " "):
        raise SystemExit("Use the Rust compiler pinned in rust-toolchain.toml.")
    generator = os.environ.get("WASM_BINDGEN_BIN")
    if generator is not None and not Path(generator).is_absolute():
        raise SystemExit("WASM_BINDGEN_BIN must select an absolute executable path.")
    generator = generator or "wasm-bindgen"
    binding = subprocess.check_output([generator, "--version"], text=True).strip()
    version = wasm_bindgen_version(root)
    if binding != "wasm-bindgen " + version:
        raise SystemExit("Preinstall wasm-bindgen-cli " + version + " matching the locked crate.")
    tsc = shutil.which(os.environ.get("TSC_BIN", "tsc"))
    if tsc is None:
        raise SystemExit("Install the TypeScript compiler pinned in mise.toml.")
    tsc = str(Path(tsc).absolute())
    typescript = subprocess.check_output([tsc, "--version"], text=True).strip()
    typescript_pin = tomllib.loads((root / "mise.toml").read_text())["tools"]["npm:typescript"]
    if typescript != "Version " + typescript_pin:
        raise SystemExit("Use the TypeScript compiler pinned in mise.toml.")
    revision, fingerprint = source_identity(root)
    env = dict(os.environ)
    flags = (
        env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
        if env.get("CARGO_ENCODED_RUSTFLAGS")
        else ([] if "CARGO_ENCODED_RUSTFLAGS" in env else env.get("RUSTFLAGS", "").split())
    )
    directory.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".web-package-", dir=directory.parent) as temporary:
        work = Path(temporary).resolve()
        workspace = work / "workspace"
        target = work / "target"
        stage_workspace(root, workspace)
        manifest = workspace / "Cargo.toml"
        env["CARGO_TARGET_DIR"] = str(target)
        cargo_home = (root / env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
            [
                *flags,
                f"--remap-path-prefix={root}=/pointer-gestures",
                f"--remap-path-prefix={work}=/pointer-gestures-web",
                f"--remap-path-prefix={cargo_home}=/cargo-home",
            ]
        )
        subprocess.run(
            [
                "cargo",
                "build",
                "--manifest-path",
                str(manifest),
                "--release",
                "--locked",
                "--offline",
                "--features",
                "web",
                "--target",
                "wasm32-unknown-unknown",
            ],
            cwd=root,
            env=env,
            check=True,
        )
        stage = work / "package"
        subprocess.run(
            [
                generator,
                str(target / "wasm32-unknown-unknown/release/pointer_gestures_wasm.wasm"),
                "--target",
                "web",
                "--out-dir",
                str(stage),
                "--out-name",
                "pointer_gestures_wasm",
            ],
            check=True,
        )
        compile_adapter(root, work, stage, tsc)
        shutil.copyfile(root / "bindings/web/package.json", stage / "package.json")
        shutil.copyfile(root / "LICENSE", stage / "LICENSE")
        shutil.copyfile(root / "docs/WEB.md", stage / "README.md")
        shutil.copytree(root / RUST_NOTICES, stage / "THIRD_PARTY_NOTICES/Rust")
        metadata = json.loads(
            subprocess.check_output(
                [
                    "cargo",
                    "metadata",
                    "--manifest-path",
                    str(manifest),
                    "--features",
                    "web",
                    "--locked",
                    "--offline",
                    "--format-version",
                    "1",
                ],
                cwd=root,
                env=env,
                text=True,
            )
        )
        dependencies = {}
        for package in metadata["packages"]:
            if not package["source"]:
                continue
            name = package["name"] + "-" + package["version"]
            dependencies[name] = {"source": package["source"], "license": package["license"]}
            source = Path(package["manifest_path"]).parent
            destination = stage / "THIRD_PARTY_NOTICES" / name
            destination.mkdir(parents=True)
            for notice in source.iterdir():
                if notice.is_file() and notice.name.upper().startswith(
                    ("LICENSE", "COPYING", "COPYRIGHT", "NOTICE")
                ):
                    shutil.copyfile(notice, destination / notice.name)
        if source_inputs != inputs(root):
            raise SystemExit("Browser SDK inputs changed during build; output was not replaced.")
        receipt = {
            "schemaVersion": 1,
            "sourceRepository": "https://github.com/naviapps/pointer-gestures",
            "sourceRevision": revision,
            "compiler": compiler,
            "wasmBindgen": binding,
            "typescript": typescript,
            "target": "wasm32-unknown-unknown",
            "inputs": source_inputs,
            "dependencies": dependencies,
            "outputs": package_hashes(stage),
        }
        if fingerprint is not None:
            receipt["sourceFingerprint"] = fingerprint
        (stage / "provenance.json").write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n")
        checksums = {
            **receipt["outputs"],
            "provenance.json": file_sha256(stage / "provenance.json"),
        }
        (stage / "SHA256SUMS").write_text(
            "".join(f"{checksum}  {name}\n" for name, checksum in sorted(checksums.items()))
        )
        if directory.exists():
            if (
                not (directory / "package.json").is_file()
                or json.loads((directory / "package.json").read_text())["name"]
                != "@naviapps/pointer-gestures"
            ):
                raise SystemExit("Refusing to replace an unowned browser package directory.")
        load("artifacts").publish(stage, directory, lambda: verify_package(directory, root=root))


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=root / ".web-build/package")
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    if args.verify:
        verify_package(args.output.resolve(), root=root)
    else:
        build(root, args.output.resolve())


if __name__ == "__main__":
    main()
