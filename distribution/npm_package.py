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
from sdk_tooling.cargo import runtime_notice_files, runtime_notice_inputs
from sdk_tooling.cargo_build import compiler_artifacts, rustflags
from sdk_tooling.registry_sources import RegistryInputs, lock_index, locked_package, select_notices

from distribution.source_identity import source_identity

WEB_MANIFEST = "bindings/web/rust/Cargo.toml"
RUST_SOURCE_TREES = ("bindings/web/rust/src", "crates/recognition/src", "crates/rendering/src")
WASM_TARGET = "wasm32-unknown-unknown"
RUST_NOTICES = "ThirdParty/Rust"
PROVENANCE = "provenance.json"
SCHEMA_VERSION = 2
PACKAGE_VERIFIER = Path(__file__).with_name("web_package.mjs")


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
        root / "distribution/web_package.mjs",
        root / "bindings/web/package.json",
        root / "bindings/web/tsconfig.json",
        root / WEB_MANIFEST,
        root / "docs/WEB.md",
    ]
    paths.extend((root / "crates").glob("*/Cargo.toml"))
    for name in RUST_SOURCE_TREES:
        paths.extend(ordinary_files(root / name))
    paths.extend((root / "bindings/web/src").glob("*"))
    notice_hashes = {
        f"{RUST_NOTICES}/{name}": hashlib.sha256(data).hexdigest()
        for name, data in runtime_notice_inputs(root).items()
    }
    return (
        load("artifacts").hashes(paths, root)
        | notice_hashes
        | {
            f"@sdk-tooling/{name}.py": file_sha256(Path(load(name).__file__))
            for name in ("artifacts", "cargo", "cargo_build", "registry_sources", "runtime_notices")
        }
    )


def package_data(command, directory):
    completed = subprocess.run(
        ["node", PACKAGE_VERIFIER, command, directory],
        stdout=subprocess.PIPE,
        text=True,
    )
    if completed.returncode:
        raise SystemExit(completed.returncode)
    return json.loads(completed.stdout)


def verify_package(directory, root):
    receipt = package_data("verify", directory)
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


def wasm_bindgen_version(locked):
    packages = [package for (name, _, _), package in locked.items() if name == "wasm-bindgen"]
    if len(packages) != 1 or packages[0] is None:
        raise SystemExit("Lock exactly one wasm-bindgen version for the Web SDK.")
    return packages[0]["version"]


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


def stage_registry_notices(metadata, compiled, locked, destination):
    """Copy original notices for the registry crates present in the browser build."""
    packages = {package["id"]: package for package in metadata["packages"]}
    registry = RegistryInputs()
    dependencies = {}
    # Cargo metadata resolves the whole workspace. The compiler messages select
    # the actual dependencies, including host build scripts and procedural macros.
    for package_id in sorted(compiled):
        package = packages.get(package_id)
        if package is None:
            raise ValueError("Browser build contains a package missing from Cargo metadata")
        source = package["source"]
        if source is None:
            continue
        name, version = package["name"], package["version"]
        if not source.startswith(("registry+", "sparse+")):
            raise ValueError(f"Expected a registry source for browser dependency: {name}")
        record = locked_package(locked, package)
        if not record.get("checksum"):
            raise ValueError(f"Missing locked registry checksum for browser dependency: {name}")
        crate, original_manifest = registry.inspect(package, record)
        files = select_notices(crate.files, original_manifest, crate.read)
        if not files:
            raise ValueError(f"Missing upstream license notices for browser dependency: {name}")
        label = f"{name}-{version}"
        directory = destination / label
        directory.mkdir(exist_ok=False)
        for relative, data in files.items():
            path = directory / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        dependencies[label] = {"source": source, "license": package["license"]}
    return dependencies


def build(root, directory):
    source_inputs = inputs(root)
    locked = lock_index((root / "Cargo.lock").read_bytes())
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
    version = wasm_bindgen_version(locked)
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
        compiled = {artifact["package_id"] for artifact in artifacts}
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
        shutil.copyfile(PACKAGE_VERIFIER, stage / "verify-package.mjs")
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
        dependencies = stage_registry_notices(
            metadata, compiled, locked, stage / "THIRD_PARTY_NOTICES"
        )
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
            "outputs": package_data("inventory", stage),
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
