//! Build and verify the source-pinned browser package on macOS and Linux.

mod cargo;
mod publish;

use crate::{
    MAX_FILE, MAX_PROVENANCE, PACKAGE_JSON, PROVENANCE, Result, VerifiedFiles, WASM,
    input_file::{lowercase_hex, read_bounded, sha256},
    inspect_files, inventory_files, parse_json, verify_metadata, verify_required_outputs,
};
use cargo_license_notices::runtime::{RetainedRuntimeNotices, capture_runtime, read_retained};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const RUNTIME_DIRECTORY: &str = "legal/rust-runtime";
const REGISTRY_SUPPLEMENTS: &str = "legal/registry-supplements";

const SOURCE_FILES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "mise.toml",
    "rust-toolchain.toml",
    "LICENSE",
    "distribution/web-package/Cargo.toml",
    "distribution/web-package/Cargo.lock",
    "bindings/web/package.json",
    "bindings/web/tsconfig.json",
    cargo::MANIFEST,
    "docs/WEB.md",
];

const SOURCE_TREES: &[&str] = &[
    "bindings/web/rust/src",
    "bindings/web/src",
    "crates/recognition/src",
    "crates/rendering/src",
    "distribution/web-package/src",
    RUNTIME_DIRECTORY,
    REGISTRY_SUPPLEMENTS,
];

type Hashes = BTreeMap<String, String>;

fn command_output(command: &mut Command) -> Result<Vec<u8>> {
    let output = command.stderr(Stdio::inherit()).output()?;
    ensure_success(command, output.status)?;
    Ok(output.stdout)
}

fn checked(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    ensure_success(command, status)
}

fn ensure_success(command: &Command, status: std::process::ExitStatus) -> Result<()> {
    if !status.success() {
        return Err(format!(
            "{} failed ({status})",
            command.get_program().to_string_lossy()
        )
        .into());
    }
    Ok(())
}

fn source_hashes(root: &Path) -> Result<Hashes> {
    let mut hashes = Hashes::new();
    for name in SOURCE_FILES {
        hash_source(root, &root.join(name), &mut hashes)?;
    }
    for name in SOURCE_TREES {
        hash_source_tree(root, &root.join(name), &mut hashes)?;
    }
    for entry in fs::read_dir(root.join("crates"))? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            continue;
        }
        let manifest = entry.path().join("Cargo.toml");
        match manifest.symlink_metadata() {
            Ok(_) => hash_source(root, &manifest, &mut hashes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(hashes)
}

fn hash_source_tree(root: &Path, tree: &Path, hashes: &mut Hashes) -> Result<()> {
    if tree.canonicalize()? != tree {
        return Err(format!(
            "Web SDK source directory must be ordinary: {}",
            tree.display()
        )
        .into());
    }
    for entry in fs::read_dir(tree)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            hash_source_tree(root, &path, hashes)?;
        } else {
            hash_source(root, &path, hashes)?;
        }
    }
    Ok(())
}

fn hash_source(root: &Path, path: &Path, hashes: &mut Hashes) -> Result<()> {
    let name = path
        .strip_prefix(root)?
        .to_str()
        .ok_or("Non-UTF-8 Web SDK source path")?;
    if path.canonicalize()? != path {
        return Err(format!("Web SDK source file must be ordinary: {name}").into());
    }
    hashes.insert(
        name.to_owned(),
        sha256(&read_bounded(path, MAX_FILE, "Web SDK source")?),
    );
    Ok(())
}

fn retained_notices(root: &Path, inputs: &Hashes) -> Result<RetainedRuntimeNotices> {
    let pin = read_bounded(
        &root.join("rust-toolchain.toml"),
        MAX_FILE,
        "Rust toolchain pin",
    )?;
    if inputs.get("rust-toolchain.toml") != Some(&sha256(&pin)) {
        return Err("Rust toolchain pin changed during setup".into());
    }
    let toolchain: toml::Table = toml::from_slice(&pin)?;
    let channel = toolchain
        .get("toolchain")
        .and_then(|value| value.get("channel"))
        .and_then(toml::Value::as_str)
        .ok_or("Missing toolchain.channel in rust-toolchain.toml")?;
    let retained = read_retained(&root.join(RUNTIME_DIRECTORY))?;
    if retained.version() != channel {
        return Err("Retained Rust runtime notice version differs from rust-toolchain.toml".into());
    }
    for (name, bytes) in retained.files() {
        if inputs.get(&format!("{RUNTIME_DIRECTORY}/{name}")) != Some(&sha256(bytes)) {
            return Err(
                format!("Retained Rust runtime notice changed during setup: {name}").into(),
            );
        }
    }
    Ok(retained)
}

fn input_hashes(root: &Path) -> Result<Hashes> {
    let inputs = source_hashes(root)?;
    retained_notices(root, &inputs)?;
    Ok(inputs)
}

fn output_path(path: &Path) -> Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    match absolute.canonicalize() {
        Ok(existing) => return Ok(existing),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let name = absolute
        .file_name()
        .ok_or("Expected a Web SDK output directory")?;
    let parent = absolute
        .parent()
        .ok_or("Expected a Web SDK output parent directory")?;
    fs::create_dir_all(parent)?;
    Ok(parent.canonicalize()?.join(name))
}

fn executable(variable: &str, name: &str) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let name = env::var_os(variable).unwrap_or_else(|| OsString::from(name));
    if variable == "WASM_BINDGEN_BIN"
        && env::var_os(variable).is_some()
        && !Path::new(&name).is_absolute()
    {
        return Err("WASM_BINDGEN_BIN must select an absolute executable path.".into());
    }
    let executable = |path: &Path| {
        path.metadata()
            .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
    };
    if Path::new(&name).components().count() > 1 && executable(Path::new(&name)) {
        return Ok(std::path::absolute(name)?);
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|path| path.join(&name))
        .find(|path| executable(path))
        .map(std::path::absolute)
        .transpose()?
        .ok_or_else(|| format!("Could not locate the pinned executable for {variable}").into())
}

fn version(executable: &Path) -> Result<String> {
    Ok(
        String::from_utf8(command_output(Command::new(executable).arg("--version"))?)?
            .trim()
            .to_owned(),
    )
}

fn typescript_pin(root: &Path) -> Result<String> {
    let config: toml::Table = fs::read_to_string(root.join("mise.toml"))?.parse()?;
    config
        .get("vars")
        .and_then(|value| value.get("web_typescript_version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Missing the TypeScript compiler pin in mise.toml".into())
}

fn compile_adapter(root: &Path, work: &Path, stage: &Path, tsc: &Path) -> Result<()> {
    let adapter = work.join("adapter");
    fs::create_dir_all(adapter.join("src"))?;
    fs::copy(
        root.join("bindings/web/src/index.ts"),
        adapter.join("src/index.ts"),
    )?;
    fs::copy(
        stage.join("pointer_gestures_wasm.d.ts"),
        adapter.join("src/pointer_gestures_wasm.d.ts"),
    )?;
    fs::copy(
        root.join("bindings/web/tsconfig.json"),
        adapter.join("tsconfig.json"),
    )?;
    checked(
        Command::new(tsc)
            .current_dir(adapter)
            .args(["--project", "tsconfig.json", "--outDir"])
            .arg(stage),
    )
}

/// Validate verified WebAssembly bytes in the selected Node.js runtime.
pub fn validate_wasm(mut bytes: &[u8]) -> Result<()> {
    let mut node = Command::new("node")
        .args([
            "--eval",
            "if (!WebAssembly.validate(require('node:fs').readFileSync(0))) process.exit(1)",
        ])
        .stdin(Stdio::piped())
        .spawn()?;
    let result = io::copy(
        &mut bytes,
        &mut node.stdin.take().ok_or("Missing Node stdin")?,
    );
    let status = node.wait()?;
    result?;
    if !status.success() {
        return Err("Invalid SDK WebAssembly binary".into());
    }
    Ok(())
}

fn verify_inputs(recorded: &Hashes, actual: &Hashes) -> Result<()> {
    if recorded != actual {
        return Err("Browser SDK sources changed; rebuild its package.".into());
    }
    Ok(())
}

/// Check a generated Web package against its current producer inputs.
pub fn verify_package(root: &Path, output: &Path) -> Result<()> {
    #[derive(Deserialize)]
    struct Receipt {
        inputs: Hashes,
    }
    let files = inspect_files(&output.canonicalize()?, None, None, |name| name == WASM)?;
    validate_wasm(files.files[WASM].bytes())?;
    let receipt: Receipt = parse_json(&files.provenance, "Web SDK source inputs")?;
    verify_inputs(&receipt.inputs, &input_hashes(root)?)?;
    println!("Browser SDK package matches its source snapshot and exact artifact hashes.");
    Ok(())
}

/// Build, validate and publish a package, returning the verified receipt.
pub fn build_package(
    root: &Path,
    output: &Path,
    revision: &str,
    fingerprint: Option<&str>,
) -> Result<VerifiedFiles> {
    if !lowercase_hex(revision, 40) {
        return Err("Expected a full SDK source revision".into());
    }
    let inputs = source_hashes(root)?;
    let lockfile = read_bounded(&root.join("Cargo.lock"), MAX_FILE, "Cargo lockfile")?;
    if sha256(&lockfile) != inputs["Cargo.lock"] {
        return Err("Browser SDK lockfile changed during setup.".into());
    }
    let generator = executable("WASM_BINDGEN_BIN", "wasm-bindgen")?;
    let binding = version(&generator)?;
    let binding_pin = cargo::wasm_bindgen_version(&lockfile)?;
    if binding != format!("wasm-bindgen {binding_pin}") {
        return Err(format!(
            "Preinstall wasm-bindgen-cli {binding_pin} matching the locked crate."
        )
        .into());
    }
    let tsc = executable("TSC_BIN", "tsc")?;
    let typescript = version(&tsc)?;
    if typescript != format!("Version {}", typescript_pin(root)?) {
        return Err("Use the TypeScript compiler pinned in mise.toml.".into());
    }

    let output = output_path(output)?;
    let work = tempfile::Builder::new()
        .prefix(".web-package-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(
            output
                .parent()
                .ok_or("Expected Web SDK output parent directory")?,
        )?;
    let stage = work.path().join("package");
    let notices = stage.join("THIRD_PARTY_NOTICES");
    let retained = retained_notices(root, &inputs)?;
    let mut environment = env::vars_os().collect::<BTreeMap<_, _>>();
    let rustc = cargo::executable(&environment);
    let cargo_home = work.path().join("cargo-home");
    fs::create_dir(&cargo_home)?;
    environment.insert("CARGO_HOME".into(), cargo_home.into_os_string());
    checked(
        Command::new("cargo")
            .current_dir(root)
            .env_clear()
            .envs(&environment)
            .args(["fetch", "--locked"]),
    )?;
    environment.extend([
        ("RUSTC".into(), rustc.clone()),
        ("CARGO_NET_OFFLINE".into(), "true".into()),
        ("RUSTUP_AUTO_INSTALL".into(), "0".into()),
    ]);
    let runtime = capture_runtime(root, &rustc, retained, Some(&environment))?;
    let build = cargo::build(
        root,
        work.path(),
        runtime.compiler(),
        &environment,
        &lockfile,
    )?;
    let compiler = runtime.compiler().banner().to_owned();
    let snapshot = build.notices.with_runtime(runtime)?;
    fs::create_dir(&stage)?;
    snapshot.write_to(&notices)?;
    checked(
        Command::new(generator)
            .current_dir(root)
            .arg(build.wasm)
            .args(["--target", "web", "--remove-name-section", "--out-dir"])
            .arg(&stage)
            .args(["--out-name", "pointer_gestures_wasm"]),
    )?;
    compile_adapter(root, work.path(), &stage, &tsc)?;
    for (source, destination) in [
        ("bindings/web/package.json", "package.json"),
        ("LICENSE", "LICENSE"),
        ("docs/WEB.md", "README.md"),
    ] {
        fs::copy(root.join(source), stage.join(destination))?;
    }

    // The stage is private and all generators have exited. Validate the bytes used
    // to compute the receipt before publishing the same directory.
    let mut wasm = Vec::new();
    let (outputs, remaining) = inventory_files(&stage, |name, bytes| {
        match name {
            WASM => wasm = bytes,
            PACKAGE_JSON => verify_metadata(&bytes)?,
            _ => {}
        }
        Ok(())
    })?;
    verify_required_outputs(&outputs)?;
    validate_wasm(&wasm)?;
    let file_count = outputs.len() + 1;
    let mut receipt = json!({
        "schemaVersion": 2,
        "sourceRepository": "https://github.com/naviapps/pointer-gestures",
        "sourceRevision": revision,
        "compiler": compiler,
        "wasmBindgen": binding,
        "typescript": typescript,
        "target": cargo::TARGET,
        "inputs": inputs,
        "outputs": outputs,
    });
    if let Some(fingerprint) = fingerprint {
        receipt["sourceFingerprint"] = fingerprint.into();
    }
    let mut receipt = serde_json::to_vec_pretty(&receipt)?;
    receipt.push(b'\n');
    if u64::try_from(receipt.len())? > MAX_PROVENANCE.min(remaining) {
        return Err("SDK provenance exceeds the package size limit".into());
    }
    fs::File::create_new(stage.join(PROVENANCE))?.write_all(&receipt)?;
    publish::verified(&stage, &output, || {
        verify_inputs(&inputs, &input_hashes(root)?)
    })?;
    println!("Browser SDK package matches its source snapshot and exact artifact hashes.");
    Ok(VerifiedFiles {
        file_count,
        source_revision: revision.to_owned(),
        provenance_sha256: sha256(&receipt),
        provenance: receipt,
        files: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_wasm_headers_and_bodies() -> Result<()> {
        validate_wasm(b"\0asm\x01\0\0\0")?;
        for malformed in [b"not wasm".as_slice(), b"\0asm\x01\0\0\0\x01\xff"] {
            let error = validate_wasm(malformed).unwrap_err();
            assert!(error.to_string().contains("Invalid SDK WebAssembly binary"));
        }
        Ok(())
    }

    #[test]
    fn retained_notices_follow_the_sdk_toolchain_pin_and_input_snapshot() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let pin = root.join("rust-toolchain.toml");
        fs::write(&pin, include_bytes!("../../../rust-toolchain.toml"))?;
        let runtime = root.join(RUNTIME_DIRECTORY);
        fs::create_dir_all(&runtime)?;
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(RUNTIME_DIRECTORY);
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            fs::copy(entry.path(), runtime.join(entry.file_name()))?;
        }
        fs::write(
            runtime.join("README.md"),
            b"Information about the retained originals",
        )?;
        let mut inputs = Hashes::new();
        hash_source(&root, &pin, &mut inputs)?;
        hash_source_tree(&root, &runtime, &mut inputs)?;
        let retained = retained_notices(&root, &inputs)?;
        assert!(inputs.contains_key(&format!("{RUNTIME_DIRECTORY}/README.md")));
        assert!(!retained.files().contains_key("README.md"));
        for (name, bytes) in retained.files() {
            assert_eq!(
                inputs[&format!("{RUNTIME_DIRECTORY}/{name}")],
                sha256(bytes)
            );
        }
        let mut changed_inputs = inputs.clone();
        changed_inputs.remove(&format!("{RUNTIME_DIRECTORY}/LICENSE-MIT"));
        assert!(retained_notices(&root, &changed_inputs).is_err());
        fs::write(&pin, "[toolchain]\nchannel = \"1.99.1\"\n")?;
        assert!(retained_notices(&root, &inputs).is_err());
        hash_source(&root, &pin, &mut inputs)?;
        assert!(retained_notices(&root, &inputs).is_err());
        Ok(())
    }

    #[test]
    fn source_inventory_is_relocatable_and_detects_changed_producer_inputs() -> Result<()> {
        fn snapshot(root: &Path) -> Result<()> {
            for name in SOURCE_FILES.iter().copied().chain([
                "crates/rendering/Cargo.toml",
                "crates/rendering/src/data/fixture.txt",
                "legal/rust-runtime/provenance.json",
                "legal/registry-supplements/catalog.json",
                "legal/registry-supplements/originals/objc2-upstream/LICENSE.md",
            ]) {
                let path = root.join(name);
                fs::create_dir_all(path.parent().unwrap())?;
                fs::write(path, name)?;
            }
            for name in SOURCE_TREES {
                fs::create_dir_all(root.join(name))?;
            }
            Ok(())
        }

        let scratch = tempfile::tempdir()?;
        let first = scratch.path().canonicalize()?.join("first");
        let second = scratch.path().canonicalize()?.join("second source");
        snapshot(&first)?;
        snapshot(&second)?;
        let expected = source_hashes(&first)?;
        fs::write(second.join("crates/README.md"), "Cargo package guide")?;
        verify_inputs(&expected, &source_hashes(&second)?)?;
        for name in [
            "crates/rendering/Cargo.toml",
            "crates/rendering/src/data/fixture.txt",
            "distribution/web-package/Cargo.lock",
            "legal/rust-runtime/provenance.json",
            "legal/registry-supplements/catalog.json",
            "legal/registry-supplements/originals/objc2-upstream/LICENSE.md",
        ] {
            fs::write(second.join(name), b"updated")?;
            let actual = source_hashes(&second)?;
            assert!(verify_inputs(&expected, &actual).is_err());
            assert_eq!(
                actual
                    .iter()
                    .filter(|(key, value)| expected.get(*key) != Some(*value))
                    .map(|(name, _)| name.as_str())
                    .collect::<Vec<_>>(),
                [name]
            );
            fs::write(second.join(name), name)?;
        }
        Ok(())
    }
}
