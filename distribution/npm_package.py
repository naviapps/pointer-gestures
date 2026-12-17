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
from sdk_tooling.cargo import runtime_notice_files_with_compiler, runtime_notice_inputs
from sdk_tooling.cargo_build import compiler_artifacts, rustflags
from sdk_tooling.runtime_notices import LIBRARY_NOTICE

from distribution.source_identity import source_identity

WEB_MANIFEST = "bindings/web/rust/Cargo.toml"
RUST_SOURCE_TREES = ("bindings/web/rust/src", "crates/recognition/src", "crates/rendering/src")
WASM_TARGET = "wasm32-unknown-unknown"
RUST_NOTICES = "ThirdParty/Rust"
PROVENANCE = "provenance.json"
SCHEMA_VERSION = 2
PACKAGE_VERIFIER = Path("distribution/web_package.mjs")
VERIFIER_SOURCE = Path("distribution/web-package")


def ordinary_files(directory):
    for path in (directory, *directory.rglob("*")):
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ValueError(f"Browser SDK input must be an ordinary file or directory: {path}")
        if path.is_file():
            yield path


def verifier_source_hashes(root):
    crate = root / VERIFIER_SOURCE
    paths = [
        root / PACKAGE_VERIFIER,
        root / "rust-toolchain.toml",
        crate / "Cargo.toml",
        crate / "Cargo.lock",
        *ordinary_files(crate / "src"),
    ]
    if any(path.is_symlink() for path in paths):
        raise ValueError("Web SDK verifier inputs must be ordinary files.")
    return load("artifacts").hashes(paths, root)


def source_file_hashes(root):
    paths = [
        root / "Cargo.toml",
        root / "Cargo.lock",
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
    for name in RUST_SOURCE_TREES:
        paths.extend(ordinary_files(root / name))
    paths.extend((root / "bindings/web/src").glob("*"))
    return (
        load("artifacts").hashes(paths, root)
        | verifier_source_hashes(root)
        | {
            f"@sdk-tooling/{name}.py": file_sha256(Path(load(name).__file__))
            for name in (
                "adapters",
                "artifacts",
                "cargo",
                "cargo_build",
                "git_context",
                "runtime_notices",
                "vm_environment",
            )
        }
    )


def runtime_notice_hashes(notices):
    return {
        f"{RUST_NOTICES}/{name}": hashlib.sha256(data).hexdigest()
        for name, data in notices.items()
        if name != LIBRARY_NOTICE
    }


def inputs(root):
    return source_file_hashes(root) | runtime_notice_hashes(runtime_notice_inputs(root))


def package_data(root, *arguments, request=None):
    completed = subprocess.run(
        arguments,
        cwd=root,
        input=json.dumps(request) if request is not None else None,
        stdout=subprocess.PIPE,
        text=True,
    )
    if completed.returncode:
        raise SystemExit(completed.returncode)
    return json.loads(completed.stdout)


def package_verifier(root):
    return Path(package_data(root, "node", root / PACKAGE_VERIFIER, "build"))


def verify_package(directory, root, *, verifier=None, provenance_sha256=None):
    command = [
        "node",
        root / PACKAGE_VERIFIER,
        "verify",
        directory,
        verifier or package_verifier(root),
    ]
    if provenance_sha256 is not None:
        command.append(provenance_sha256)
    receipt = package_data(root, *command)
    if receipt.get("inputs") != inputs(root):
        raise SystemExit("Browser SDK sources changed; rebuild its package.")
    print("Browser SDK package matches its source snapshot and exact artifact hashes.")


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


def wasm_bindgen_version(lockfile):
    packages = [
        package["version"]
        for package in tomllib.loads(lockfile).get("package", [])
        if package["name"] == "wasm-bindgen"
    ]
    if len(packages) != 1:
        raise SystemExit("Lock exactly one wasm-bindgen version for the Web SDK.")
    return packages[0]


def rust_source_remaps(compiler):
    if not compiler.banner.startswith(f"rustc {compiler.version} "):
        raise SystemExit("Use the Rust compiler pinned in rust-toolchain.toml.")
    source = compiler.sysroot / "lib/rustlib/src/rust"
    # rustc can substitute the installed rust-src tree for its virtual source paths.
    destination = f"/rustc/{compiler.revision}"
    return [
        f"--remap-path-prefix={path}={destination}"
        for path in dict.fromkeys((source, source.resolve()))
    ]


def compiled_dependencies(metadata, artifacts):
    """Select the dependencies Cargo compiled, including host build scripts and procedural macros."""
    packages = {package["id"]: package for package in metadata["packages"]}
    dependencies = {}
    for artifact in artifacts:
        package = packages.get(artifact["package_id"])
        if package is None:
            raise ValueError("Browser build contains a package missing from Cargo metadata")
        if package["manifest_path"] != artifact["manifest_path"]:
            raise ValueError("Browser build package manifest differs from Cargo metadata")
        if package["source"] is not None:
            dependencies[package["id"]] = {
                key: package[key]
                for key in ("name", "version", "source", "manifest_path", "license")
            }
    return list(dependencies.values())


def build(root, directory, *, verifier=None):
    source_inputs = source_file_hashes(root)
    verifier = verifier or package_verifier(root)
    lock_bytes = (root / "Cargo.lock").read_bytes()
    if hashlib.sha256(lock_bytes).hexdigest() != source_inputs["Cargo.lock"]:
        raise SystemExit("Browser SDK lockfile changed during setup.")
    lockfile = lock_bytes.decode("utf-8")
    env = dict(os.environ)
    env["RUSTC"] = env.get("RUSTC") or env.get("CARGO_BUILD_RUSTC") or "rustc"
    notices, compiler = runtime_notice_files_with_compiler(root, env)
    source_inputs |= runtime_notice_hashes(notices)
    source_remaps = rust_source_remaps(compiler)
    generator = os.environ.get("WASM_BINDGEN_BIN")
    if generator is not None and not Path(generator).is_absolute():
        raise SystemExit("WASM_BINDGEN_BIN must select an absolute executable path.")
    generator = generator or "wasm-bindgen"
    binding = subprocess.check_output([generator, "--version"], text=True).strip()
    version = wasm_bindgen_version(lockfile)
    if binding != "wasm-bindgen " + version:
        raise SystemExit("Preinstall wasm-bindgen-cli " + version + " matching the locked crate.")
    tsc = shutil.which(os.environ.get("TSC_BIN", "tsc"))
    if tsc is None:
        raise SystemExit("Install the TypeScript compiler pinned in mise.toml.")
    tsc = str(Path(tsc).absolute())
    typescript = subprocess.check_output([tsc, "--version"], text=True).strip()
    typescript_pin = tomllib.loads((root / "mise.toml").read_text())["tasks"]["_with-web-tools"][
        "tools"
    ]["npm:typescript"]
    if typescript != "Version " + typescript_pin:
        raise SystemExit("Use the TypeScript compiler pinned in mise.toml.")
    revision, fingerprint = source_identity(root)
    directory.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".web-package-", dir=directory.parent) as temporary:
        work = Path(temporary).resolve()
        target = work / "target"
        env["CARGO_TARGET_DIR"] = str(target)
        cargo_home = (root / env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
            [
                *rustflags(env),
                f"--remap-path-prefix={root}=/pointer-gestures",
                f"--remap-path-prefix={work}=/pointer-gestures-web",
                f"--remap-path-prefix={cargo_home}=/cargo-home",
                *source_remaps,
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
        artifacts = compiler_artifacts(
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
            root=root,
            env=env,
        )
        artifacts = list(artifacts)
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
        dependencies = package_data(
            root,
            verifier,
            "registry-notices",
            stage / "THIRD_PARTY_NOTICES",
            request={"lockfile": lockfile, "packages": compiled_dependencies(metadata, artifacts)},
        )
        if source_inputs != inputs(root):
            raise SystemExit("Browser SDK inputs changed during build; output was not replaced.")
        receipt = {
            "schemaVersion": SCHEMA_VERSION,
            "sourceRepository": "https://github.com/naviapps/pointer-gestures",
            "sourceRevision": revision,
            "compiler": compiler.banner,
            "wasmBindgen": binding,
            "typescript": typescript,
            "target": WASM_TARGET,
            "inputs": source_inputs,
            "dependencies": dependencies,
            "outputs": package_data(root, verifier, "inventory", stage),
        }
        if fingerprint is not None:
            receipt["sourceFingerprint"] = fingerprint
        receipt_bytes = (json.dumps(receipt, indent=2, sort_keys=True) + "\n").encode()
        (stage / PROVENANCE).write_bytes(receipt_bytes)
        if directory.exists():
            if (
                not (directory / "package.json").is_file()
                or json.loads((directory / "package.json").read_text())["name"]
                != "@naviapps/pointer-gestures"
            ):
                raise SystemExit("Refusing to replace an unowned browser package directory.")
        load("artifacts").publish(
            stage,
            directory,
            lambda: verify_package(
                directory,
                root,
                verifier=verifier,
                provenance_sha256=hashlib.sha256(receipt_bytes).hexdigest(),
            ),
        )


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=root / ".web-build/package")
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--verifier", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.verifier is not None and not args.verifier.is_absolute():
        parser.error("Expected an absolute Web SDK verifier path")
    if args.verify:
        verify_package(args.output.resolve(), root=root, verifier=args.verifier)
    else:
        build(root, args.output.resolve(), verifier=args.verifier)


if __name__ == "__main__":
    main()
