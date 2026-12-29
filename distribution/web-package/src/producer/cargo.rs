use super::{REGISTRY_SUPPLEMENTS, ensure_success};
use crate::Result;
use cargo_license_notices::{
    NoticeSnapshot, artifact_packages, collect, read_build_artifacts, runtime::CompilerEvidence,
};
use cargo_metadata::Metadata;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::{self, Write},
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
    pub(super) notices: NoticeSnapshot,
}

pub(super) fn wasm_bindgen_version(lockfile: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Package {
        name: String,
        version: String,
    }

    #[derive(Deserialize)]
    struct Lockfile {
        package: Vec<Package>,
    }

    let lock: Lockfile = toml::from_slice(lockfile)?;
    let mut versions = lock
        .package
        .into_iter()
        .filter(|package| package.name == "wasm-bindgen");
    match (versions.next(), versions.next()) {
        (Some(package), None) => Ok(package.version),
        _ => Err("Lock exactly one wasm-bindgen version for the Web SDK.".into()),
    }
}

pub(super) fn executable(environment: &BTreeMap<OsString, OsString>) -> OsString {
    ["RUSTC", "CARGO_BUILD_RUSTC"]
        .into_iter()
        .find_map(|name| {
            environment
                .get(OsStr::new(name))
                .filter(|value| !value.is_empty())
                .cloned()
        })
        .unwrap_or_else(|| "rustc".into())
}

fn rustflags(
    root: &Path,
    work: &Path,
    compiler: &CompilerEvidence,
    environment: &BTreeMap<OsString, OsString>,
) -> Result<OsString> {
    let mut flags = if let Some(encoded) = environment.get(OsStr::new("CARGO_ENCODED_RUSTFLAGS")) {
        encoded.clone()
    } else {
        environment
            .get(OsStr::new("RUSTFLAGS"))
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("\x1f")
            .into()
    };
    let home = if let Some(home) = environment.get(OsStr::new("CARGO_HOME")) {
        root.join(home)
    } else {
        PathBuf::from(
            environment
                .get(OsStr::new("HOME"))
                .ok_or("Expected HOME or CARGO_HOME for Cargo")?,
        )
        .join(".cargo")
    };
    let home = home.canonicalize()?;
    let source = compiler.sysroot().join("lib/rustlib/src/rust");
    let resolved = source.canonicalize().unwrap_or(
        compiler
            .sysroot()
            .canonicalize()?
            .join("lib/rustlib/src/rust"),
    );
    // rustc can substitute the installed rust-src tree for its virtual source paths.
    let destination = format!("/rustc/{}", compiler.revision());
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

fn metadata(cargo: &mut Command) -> Result<Metadata> {
    // Cargo diagnostics may include credentials from dependency URLs or configuration.
    let output = cargo
        .args(["--format-version", "1"])
        .stderr(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(
            "Cargo metadata failed (--locked --offline). Check Cargo.lock and the dependency \
                    cache (cargo fetch --locked). Run cargo metadata --format-version 1 --locked \
                    --offline --manifest-path bindings/web/rust/Cargo.toml --features web with \
                    the matching build environment for details."
                .into(),
        );
    }
    serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "Invalid Cargo metadata JSON at line {} column {}",
            error.line(),
            error.column()
        )
        .into()
    })
}

pub(super) fn build(
    root: &Path,
    work: &Path,
    compiler: &CompilerEvidence,
    environment: &BTreeMap<OsString, OsString>,
    lockfile: &[u8],
) -> Result<Build> {
    let target_dir = work.join("target");
    let flags = rustflags(root, work, compiler, environment)?;
    let cargo = |operation: &str| {
        let mut cargo = Command::new("cargo");
        cargo
            .current_dir(root)
            .env_clear()
            .envs(environment)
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
    if !output.status.success() {
        io::stderr().lock().write_all(&output.stdout)?;
    }
    ensure_success(&build, output.status)?;
    let artifacts = read_build_artifacts(output.stdout.as_slice())?;
    let metadata = metadata(&mut cargo("metadata"))?;
    if metadata.workspace_root.as_std_path() != root {
        return Err("Cargo metadata points to a different Web SDK workspace".into());
    }
    let manifest = root.join(MANIFEST);
    let package = metadata
        .packages
        .iter()
        .find(|package| {
            package.name == "pointer-gestures-wasm"
                && package.manifest_path.as_std_path() == manifest
                && metadata.workspace_members.contains(&package.id)
        })
        .ok_or("Cargo metadata is missing the Web SDK package")?;
    let wasm = target_dir
        .join(TARGET)
        .join(PROFILE)
        .join("pointer_gestures_wasm.wasm");
    if !artifacts.iter().any(|artifact| {
        artifact.package_id == package.id
            && artifact.manifest_path.as_std_path() == manifest
            && artifact
                .filenames
                .iter()
                .any(|path| path.as_std_path() == wasm)
    }) {
        return Err("Cargo did not report the Web SDK Wasm artifact".into());
    }
    let packages = artifact_packages(&metadata, &artifacts)?;
    Ok(Build {
        wasm,
        notices: collect(
            lockfile,
            packages,
            &metadata.workspace_members,
            Some(&root.join(REGISTRY_SUPPLEMENTS)),
        )?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn metadata_diagnostics_do_not_expose_credentials() -> Result<()> {
        const PROBE: &str = "POINTER_GESTURES_TEST_METADATA_DIAGNOSTICS";
        // Run the fixture in a child test process to catch inherited stderr as well as errors.
        if env::var_os(PROBE).is_some() {
            for script in [
                "echo fixture-user:fixture-password >&2; exit 1",
                r#"echo fixture-user:fixture-password >&2; echo '{"version":"fixture-password"}'"#,
            ] {
                let error = metadata(Command::new("/bin/sh").args(["-c", script])).unwrap_err();
                eprintln!("{error}");
            }
            return Ok(());
        }
        let output = Command::new(env::current_exe()?)
            .args([
                "--nocapture",
                "metadata_diagnostics_do_not_expose_credentials",
            ])
            .env(PROBE, "1")
            .output()?;
        assert!(output.status.success());
        let stderr = String::from_utf8(output.stderr)?;
        assert!(stderr.contains("Cargo metadata failed (--locked --offline)"));
        assert!(stderr.contains("cargo metadata --format-version 1 --locked --offline"));
        assert!(stderr.contains("Invalid Cargo metadata JSON at line"));
        assert!(!stderr.contains("fixture-user"));
        assert!(!stderr.contains("fixture-password"));
        Ok(())
    }
}
