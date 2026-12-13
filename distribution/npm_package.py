"""Build or verify a source-pinned, self-contained browser SDK package."""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path

from sdk_tooling.adapters import load
from sdk_tooling.artifacts import file_sha256
from sdk_tooling.cargo import runtime_notice_files

from distribution.source_identity import source_identity

WEB_MANIFEST = "bindings/web/rust/Cargo.toml"
RUST_SOURCE_TREES = ("bindings/web/rust/src", "crates/recognition/src", "crates/rendering/src")
WASM_TARGET = "wasm32-unknown-unknown"
RUST_NOTICES = "ThirdParty/Rust"
PROVENANCE = "provenance.json"
SCHEMA_VERSION = 2


def ordinary_files(directory):
    for path in (directory, *directory.rglob("*")):
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ValueError(f"Browser SDK input must be an ordinary file or directory: {path}")
        if path.is_file():
            yield path


def inputs(root):
    paths = [
        root / "Cargo.toml",
        root / "Cargo.lock",
        root / "rust-toolchain.toml",
        root / "mise.toml",
        root / "sdk-tooling.toml",
        root / "LICENSE",
        root / "distribution/npm_package.py",
        root / "distribution/source_identity.py",
        root / "bindings/web/package.json",
        root / "bindings/web/tsconfig.json",
        root / WEB_MANIFEST,
        root / "docs/WEB.md",
    ]
    paths.extend((root / "crates").glob("*/Cargo.toml"))
    for name in (*RUST_SOURCE_TREES, RUST_NOTICES):
        paths.extend(ordinary_files(root / name))
    paths.extend((root / "bindings/web/src").glob("*"))
    return load("artifacts").hashes(paths, root) | {
        f"@sdk-tooling/{name}.py": file_sha256(Path(load(name).__file__))
        for name in ("artifacts", "cargo", "runtime_notices")
    }


def package_hashes(directory):
    return load("artifacts").hashes(
        [path for path in ordinary_files(directory) if path != directory / PROVENANCE],
        directory,
    )


def verify_package(directory, *, root=None, source_revision=None, provenance_sha256=None):
    provenance = directory / PROVENANCE
    if provenance.is_symlink() or not provenance.is_file():
        raise SystemExit("Browser SDK provenance must be an ordinary file.")
    data = provenance.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if provenance_sha256 is not None and digest != provenance_sha256:
        raise SystemExit("SDK package provenance differs.")
    receipt = json.loads(data)
    if not isinstance(receipt, dict) or receipt.get("schemaVersion") != SCHEMA_VERSION:
        raise SystemExit("Unsupported browser SDK provenance format.")
    if source_revision is not None and receipt.get("sourceRevision") != source_revision:
        raise SystemExit("SDK package source differs.")
    if root is not None and receipt.get("inputs") != inputs(root):
        raise SystemExit("Browser SDK sources changed; rebuild its package.")
    if receipt.get("outputs") != package_hashes(directory):
        raise SystemExit("Browser SDK package bytes differ from provenance.")
    if root is not None:
        print("Browser SDK package matches its source snapshot and exact artifact hashes.")
    return digest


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
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    versions = [entry["version"] for entry in lock["package"] if entry["name"] == "wasm-bindgen"]
    if len(versions) != 1:
        raise SystemExit("Lock exactly one wasm-bindgen version for the Web SDK.")
    return versions[0]


def rustc_version_and_remaps(rustc, root, env, expected_version):
    version = subprocess.check_output([rustc, "-vV"], cwd=root, env=env, text=True).strip()
    compiler = version.split("\n", 1)[0]
    commit = re.search(r"^commit-hash: ([0-9a-f]{40})$", version, re.MULTILINE)
    if not compiler.startswith(f"rustc {expected_version} ") or commit is None:
        raise SystemExit("Use the Rust compiler pinned in rust-toolchain.toml.")
    sysroot = subprocess.check_output(
        [rustc, "--print", "sysroot"], cwd=root, env=env, text=True
    ).strip()
    if not sysroot:
        raise SystemExit("Rust compiler did not report its sysroot.")
    source = root / sysroot / "lib/rustlib/src/rust"
    # rustc can substitute the installed rust-src tree for its virtual source paths.
    destination = f"/rustc/{commit[1]}"
    return compiler, [
        f"--remap-path-prefix={path}={destination}"
        for path in dict.fromkeys((source, source.resolve()))
    ]


def build(root, directory):
    source_inputs = inputs(root)
    expected_compiler = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"][
        "channel"
    ]
    env = dict(os.environ)
    env["RUSTC"] = env.get("RUSTC") or env.get("CARGO_BUILD_RUSTC") or "rustc"
    compiler, rust_source_remaps = rustc_version_and_remaps(
        env["RUSTC"], root, env, expected_compiler
    )
    notices = runtime_notice_files(root, env)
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
    flags = (
        env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
        if env.get("CARGO_ENCODED_RUSTFLAGS")
        else ([] if "CARGO_ENCODED_RUSTFLAGS" in env else env.get("RUSTFLAGS", "").split())
    )
    directory.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".web-package-", dir=directory.parent) as temporary:
        work = Path(temporary).resolve()
        target = work / "target"
        env["CARGO_TARGET_DIR"] = str(target)
        cargo_home = (root / env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
            [
                *flags,
                f"--remap-path-prefix={root}=/pointer-gestures",
                f"--remap-path-prefix={work}=/pointer-gestures-web",
                f"--remap-path-prefix={cargo_home}=/cargo-home",
                *rust_source_remaps,
            ]
        )
        cargo_options = [
            "--manifest-path",
            WEB_MANIFEST,
            "--locked",
            "--offline",
            "--features",
            "web",
        ]
        build_messages = subprocess.check_output(
            [
                "cargo",
                "build",
                *cargo_options,
                "--profile",
                "browser",
                "--target",
                WASM_TARGET,
                "--message-format=json-render-diagnostics",
            ],
            cwd=root,
            env=env,
            text=True,
        )
        compiled = {
            message["package_id"]
            for line in build_messages.splitlines()
            if (message := json.loads(line))["reason"] == "compiler-artifact"
        }
        stage = work / "package"
        subprocess.run(
            [
                generator,
                str(target / WASM_TARGET / "browser/pointer_gestures_wasm.wasm"),
                "--target",
                "web",
                "--remove-name-section",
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
        rust_notices = stage / "THIRD_PARTY_NOTICES/Rust"
        rust_notices.mkdir(parents=True)
        for name, data in notices.items():
            (rust_notices / name).write_bytes(data)
        metadata = json.loads(
            subprocess.check_output(
                [
                    "cargo",
                    "metadata",
                    *cargo_options,
                    "--format-version",
                    "1",
                ],
                cwd=root,
                env=env,
                text=True,
            )
        )
        dependencies = {}
        packages = {package["id"]: package for package in metadata["packages"]}
        # Cargo metadata resolves the workspace. Only the actual browser build
        # determines which dependency notices are distributed.
        for package_id in sorted(compiled):
            package = packages[package_id]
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
            "schemaVersion": SCHEMA_VERSION,
            "sourceRepository": "https://github.com/naviapps/pointer-gestures",
            "sourceRevision": revision,
            "compiler": compiler,
            "wasmBindgen": binding,
            "typescript": typescript,
            "target": WASM_TARGET,
            "inputs": source_inputs,
            "dependencies": dependencies,
            "outputs": package_hashes(stage),
        }
        if fingerprint is not None:
            receipt["sourceFingerprint"] = fingerprint
        (stage / PROVENANCE).write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n")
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
