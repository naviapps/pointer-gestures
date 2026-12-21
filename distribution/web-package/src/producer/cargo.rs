use super::{command_output, ensure_success};
use crate::{Result, registry_notices::Package};
use sdk_rust_runtime_notices::CompilerNotice;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    io::BufRead,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(super) const TARGET: &str = "wasm32-unknown-unknown";
pub(super) const MANIFEST: &str = "bindings/web/rust/Cargo.toml";
const PROFILE: &str = "browser";
const OPTIONS: &[&str] = &[
    "--manifest-path",
    MANIFEST,
    "--locked",
    "--offline",
    "--features",
    "web",
];

pub(super) struct Build {
    pub(super) wasm: PathBuf,
    pub(super) packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
}

#[derive(Deserialize)]
struct MetadataPackage {
    id: String,
    name: String,
    version: String,
    source: Option<String>,
    manifest_path: PathBuf,
    license: Option<String>,
}

#[derive(Deserialize)]
struct Artifact {
    package_id: String,
    manifest_path: PathBuf,
    filenames: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(tag = "reason")]
enum Message {
    #[serde(rename = "compiler-artifact")]
    Artifact(Artifact),
    #[serde(rename = "compiler-message")]
    Diagnostic { message: Diagnostic },
    #[serde(rename = "build-finished")]
    Finished { success: bool },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Diagnostic {
    rendered: Option<String>,
}

pub(super) fn wasm_bindgen_version(lockfile: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Lockfile {
        package: Vec<LockedPackage>,
    }
    #[derive(Deserialize)]
    struct LockedPackage {
        name: String,
        version: String,
    }
    let lock: Lockfile = toml::from_str(std::str::from_utf8(lockfile)?)?;
    let mut versions = lock
        .package
        .into_iter()
        .filter(|package| package.name == "wasm-bindgen");
    match (versions.next(), versions.next()) {
        (Some(package), None) => Ok(package.version),
        _ => Err("Lock exactly one wasm-bindgen version for the Web SDK.".into()),
    }
}

pub(super) fn executable() -> OsString {
    ["RUSTC", "CARGO_BUILD_RUSTC"]
        .into_iter()
        .find_map(|name| env::var_os(name).filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "rustc".into())
}

fn rustflags(root: &Path, work: &Path, compiler: &CompilerNotice) -> Result<OsString> {
    let mut flags = if let Some(encoded) = env::var_os("CARGO_ENCODED_RUSTFLAGS") {
        encoded
    } else {
        env::var("RUSTFLAGS")
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("\x1f")
            .into()
    };
    let home = if let Some(home) = env::var_os("CARGO_HOME") {
        root.join(home)
    } else {
        PathBuf::from(env::var_os("HOME").ok_or("Expected HOME or CARGO_HOME for Cargo")?)
            .join(".cargo")
    };
    let home = home.canonicalize()?;
    let source = compiler.sysroot.join("lib/rustlib/src/rust");
    let resolved = source.canonicalize().unwrap_or(
        compiler
            .sysroot
            .canonicalize()?
            .join("lib/rustlib/src/rust"),
    );
    // rustc can substitute the installed rust-src tree for its virtual source paths.
    let destination = format!("/rustc/{}", compiler.revision);
    let mut remaps = vec![
        (root, "/pointer-gestures"),
        (work, "/pointer-gestures-web"),
        (home.as_path(), "/cargo-home"),
        (source.as_path(), destination.as_str()),
    ];
    if source != resolved {
        remaps.push((resolved.as_path(), destination.as_str()));
    }
    for (source, destination) in remaps {
        if !flags.is_empty() {
            flags.push("\x1f");
        }
        flags.push("--remap-path-prefix=");
        flags.push(source);
        flags.push("=");
        flags.push(destination);
    }
    Ok(flags)
}

fn artifacts(bytes: &[u8]) -> Result<Vec<Artifact>> {
    let mut artifacts = Vec::new();
    for line in bytes.lines() {
        let line = line?;
        if !line.starts_with('{') {
            continue;
        }
        match serde_json::from_str(&line)? {
            Message::Artifact(artifact) => artifacts.push(artifact),
            Message::Finished { success: true } => return Ok(artifacts),
            Message::Finished { success: false } => break,
            Message::Diagnostic {
                message:
                    Diagnostic {
                        rendered: Some(rendered),
                    },
            } => eprint!("{rendered}"),
            _ => {}
        }
    }
    Err("Cargo did not report a successful Web build".into())
}

fn compiled_packages(metadata: Metadata, artifacts: &[Artifact]) -> Result<Vec<Package>> {
    let packages = metadata
        .packages
        .iter()
        .map(|package| (package.id.as_str(), package))
        .collect::<BTreeMap<_, _>>();
    let mut compiled = BTreeMap::new();
    for artifact in artifacts {
        let package = packages
            .get(artifact.package_id.as_str())
            .ok_or("Browser build contains a package missing from Cargo metadata")?;
        if package.manifest_path != artifact.manifest_path {
            return Err("Browser build package manifest differs from Cargo metadata".into());
        }
        if let Some(source) = &package.source {
            compiled.entry(&package.id).or_insert_with(|| Package {
                name: package.name.clone(),
                version: package.version.clone(),
                source: source.clone(),
                manifest_path: package.manifest_path.clone(),
                license: package.license.clone(),
            });
        }
    }
    Ok(compiled.into_values().collect())
}

pub(super) fn build(
    root: &Path,
    work: &Path,
    compiler: &CompilerNotice,
    rustc: &OsStr,
) -> Result<Build> {
    let target_dir = work.join("target");
    let flags = rustflags(root, work, compiler)?;
    let cargo = |operation: &str| {
        let mut cargo = Command::new("cargo");
        cargo
            .current_dir(root)
            .env("RUSTC", rustc)
            .env("CARGO_TARGET_DIR", &target_dir)
            .env("CARGO_ENCODED_RUSTFLAGS", &flags)
            .arg(operation)
            .args(OPTIONS);
        cargo
    };
    let mut build = cargo("build");
    let output = build
        .args([
            "--profile",
            PROFILE,
            "--target",
            TARGET,
            "--message-format=json-render-diagnostics",
        ])
        .stderr(Stdio::inherit())
        .output()?;
    let artifacts = artifacts(&output.stdout);
    ensure_success(&build, output.status)?;
    let artifacts = artifacts?;
    let wasm = target_dir
        .join(TARGET)
        .join(PROFILE)
        .join("pointer_gestures_wasm.wasm");
    if !artifacts.iter().any(|artifact| {
        artifact.manifest_path == root.join(MANIFEST) && artifact.filenames.contains(&wasm)
    }) {
        return Err("Cargo did not report the Web SDK Wasm artifact".into());
    }
    let metadata = command_output(cargo("metadata").args(["--format-version", "1"]))?;
    Ok(Build {
        wasm,
        packages: compiled_packages(serde_json::from_slice(&metadata)?, &artifacts)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selects_compiled_registry_packages_using_cargo_identity_and_manifest() -> Result<()> {
        let crates = [
            "workspace",
            "compiled-target",
            "host-proc-macro",
            "host-build-script",
            "metadata-only",
        ];
        let metadata = || {
            serde_json::from_value(json!({
                "packages": crates.map(|name| json!({
                    "id": name,
                    "name": name,
                    "version": "1.0.0",
                    "source": (name != "workspace").then_some("registry+https://github.com/rust-lang/crates.io-index"),
                    "manifest_path": format!("{name}/Cargo.toml"),
                    "license": "MIT"
                }))
            }))
        };
        let messages = crates[..4]
            .iter()
            .chain([&crates[2]])
            .map(|name| {
                json!({
                    "reason": "compiler-artifact",
                    "package_id": name,
                    "manifest_path": format!("{name}/Cargo.toml"),
                    "filenames": [],
                })
                .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(artifacts(messages.as_bytes()).is_err());
        let messages = format!("{messages}\n{{\"reason\":\"build-finished\",\"success\":true}}");
        let mut artifacts = artifacts(messages.as_bytes())?;
        let packages = compiled_packages(metadata()?, &artifacts)?;
        assert_eq!(
            packages
                .iter()
                .map(|package| package.name.as_str())
                .collect::<Vec<_>>(),
            ["compiled-target", "host-build-script", "host-proc-macro"],
        );
        artifacts[2].manifest_path = "other/Cargo.toml".into();
        assert!(
            compiled_packages(metadata()?, &artifacts)
                .unwrap_err()
                .to_string()
                .contains("manifest differs")
        );
        artifacts[2].package_id = "missing".into();
        assert!(
            compiled_packages(metadata()?, &artifacts)
                .unwrap_err()
                .to_string()
                .contains("missing from Cargo metadata")
        );
        Ok(())
    }
}
