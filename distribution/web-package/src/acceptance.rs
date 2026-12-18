use clap::Parser;
use pointer_gestures_web_package::{
    Result, VerifiedFiles, build_package, compare_provenance, inspect_files, verify_package,
};
use serde_json::json;
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Component, Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::consumer::check as check_consumer;

const PACKAGE: &str = ".web-build/package";
const SOURCE_COMMIT: &str = "VM_RUNNER_SOURCE_COMMIT";
const SOURCE_FINGERPRINT: &str = "VM_RUNNER_SOURCE_FINGERPRINT";
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupt(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

#[derive(Parser)]
#[command(about = "Build the source-pinned Web SDK package")]
struct Build {
    /// Generated package (default: .web-build/package)
    #[arg(long)]
    output: Option<PathBuf>,
    /// Check an existing package against the current source inputs
    #[arg(long)]
    verify: bool,
    /// Run binding tests and the installed npm and TypeScript consumer
    #[arg(long, conflicts_with = "verify")]
    check_consumer: bool,
}

#[derive(Parser)]
#[command(about = "Check an existing Web SDK package in an independent npm client")]
struct Consumer {
    /// Compile the TypeScript fixture and check the declaration export
    #[arg(long)]
    types_only: bool,
    /// Run Web binding tests before checking the installed consumer
    #[arg(long, conflicts_with = "types_only")]
    binding_tests: bool,
    /// Generated package (default: .web-build/package)
    package: Option<PathBuf>,
}

#[derive(Parser)]
#[command(about = "Compare a committed Web SDK build across independent source paths")]
struct Reproduce {
    /// Skip the Web consumers
    #[arg(long)]
    reproduce_only: bool,
    /// Retain browser evidence outside the source checkout
    #[arg(long, conflicts_with = "reproduce_only")]
    artifacts: Option<PathBuf>,
    #[arg(long, hide = true)]
    compare_snapshots: Option<PathBuf>,
}

#[derive(Parser)]
#[command(about = "Run browser acceptance using the pinned Node runtime")]
struct Browser {
    /// Absolute evidence path outside source
    #[arg(long)]
    artifacts: Option<PathBuf>,
    /// Generated package (default: .web-build/package)
    #[arg(long)]
    package: Option<PathBuf>,
    /// Commit of a previously verified SDK package
    #[arg(long)]
    source_revision: Option<String>,
    /// Expected SHA-256 of the package provenance
    #[arg(long)]
    provenance_sha256: Option<String>,
}

fn hexadecimal(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn checked(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!(
            "{} failed ({status})",
            command.get_program().to_string_lossy()
        )
        .into());
    }
    Ok(())
}

fn repository_environment(command: &mut Command) -> Result<()> {
    let output = Command::new("git")
        .args(["rev-parse", "--local-env-vars"])
        .output()?;
    if !output.status.success() {
        return Err("Could not read Git repository environment variables".into());
    }
    // Discard another checkout's Git paths while preserving caller configuration.
    for name in std::str::from_utf8(&output.stdout)?
        .lines()
        .filter(|name| !matches!(*name, "GIT_CONFIG_PARAMETERS" | "GIT_CONFIG_COUNT"))
        .chain(["GIT_NAMESPACE", "GIT_QUARANTINE_PATH"])
    {
        command.env_remove(name);
    }
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1");
    Ok(())
}

fn git(root: &Path) -> Result<Command> {
    let mut command = Command::new("git");
    command.current_dir(root);
    repository_environment(&mut command)?;
    Ok(command)
}

fn captured_identity(
    commit: Option<OsString>,
    fingerprint: Option<OsString>,
) -> Result<Option<(String, Option<String>)>> {
    if commit.is_none() && fingerprint.is_none() {
        return Ok(None);
    }
    let fingerprint = fingerprint
        .map(OsString::into_string)
        .transpose()
        .map_err(|_| "Captured source requires a valid workspace SHA-256")?;
    if fingerprint
        .as_ref()
        .is_some_and(|value| !hexadecimal(value, 64))
    {
        return Err("Captured source requires a valid workspace SHA-256".into());
    }
    let commit = commit
        .and_then(|value| value.into_string().ok())
        .unwrap_or_default();
    if !hexadecimal(&commit, 40) {
        return Err("Invalid source commit identity".into());
    }
    Ok(Some((commit, fingerprint)))
}

fn source_identity(root: &Path, allow_captured: bool) -> Result<(String, Option<String>)> {
    if allow_captured
        && let Some(identity) =
            captured_identity(env::var_os(SOURCE_COMMIT), env::var_os(SOURCE_FINGERPRINT))?
    {
        return Ok(identity);
    }
    let revision = {
        let output = git(root)?
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "rev-parse",
                "--verify",
                "HEAD",
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()?;
        if !output.status.success() {
            return Err("SDK source Git operation failed".into());
        }
        String::from_utf8(output.stdout)?.trim().to_owned()
    };
    if !hexadecimal(&revision, 40) {
        return Err("Invalid source commit identity".into());
    }
    Ok((revision, None))
}

pub(crate) fn build(options: &[OsString]) -> Result<()> {
    let args = Build::parse_from(
        std::iter::once(OsStr::new("build-web-package"))
            .chain(options.iter().map(OsString::as_os_str)),
    );
    let root = env::current_dir()?.canonicalize()?;
    let output = args.output.unwrap_or_else(|| root.join(PACKAGE));
    if args.verify {
        return verify_package(&root, &output);
    }
    let (revision, fingerprint) = source_identity(&root, true)?;
    build_package(&root, &output, &revision, fingerprint.as_deref())?;
    if args.check_consumer {
        check_consumer(&root, &output, false, true, None)?;
    }
    Ok(())
}

pub(crate) fn consumer(options: &[OsString]) -> Result<()> {
    let args = Consumer::parse_from(
        std::iter::once(OsStr::new("check-web-consumer"))
            .chain(options.iter().map(OsString::as_os_str)),
    );
    let root = env::current_dir()?.canonicalize()?;
    let package = args
        .package
        .or_else(|| env::var_os("POINTER_GESTURES_WEB_PACKAGE").map(PathBuf::from))
        .unwrap_or_else(|| root.join(PACKAGE));
    check_consumer(&root, &package, args.types_only, args.binding_tests, None)?;
    Ok(())
}

fn outside(path: &Path, source: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err("Expected absolute temporary and evidence paths".into());
    }
    // Resolve existing ancestors so absent evidence directories can be created safely.
    let mut resolved = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            resolved.pop();
            continue;
        }
        resolved.push(part);
        match fs::symlink_metadata(&resolved) {
            Ok(_) => resolved = resolved.canonicalize()?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    if resolved.starts_with(source) {
        return Err("Expected temporary and evidence paths outside source".into());
    }
    Ok(resolved)
}

fn evidence_paths(root: &Path, artifacts: Option<&Path>) -> Result<(PathBuf, Option<PathBuf>)> {
    let temp = env::var_os("RUNNER_TEMP")
        .filter(|value| !value.is_empty())
        .map_or_else(env::temp_dir, PathBuf::from);
    Ok((
        outside(&temp, root)?,
        artifacts.map(|path| outside(path, root)).transpose()?,
    ))
}

pub(crate) fn executable(name: &str) -> Result<PathBuf> {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|path| path.join(name))
        .find(|path| {
            path.metadata()
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        })
        .map(std::path::absolute)
        .transpose()?
        .ok_or_else(|| "Run with the Node and npm versions selected by mise".into())
}

fn pin(root: &Path, file: &str, table: &str, key: &str) -> Result<String> {
    let config: toml::Table = fs::read_to_string(root.join(file))?.parse()?;
    config
        .get(table)
        .and_then(|value| value.get(key))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("Missing {table}.{key} in {file}").into())
}

fn launch_browser(
    root: &Path,
    source: &str,
    package: &Path,
    verified: &VerifiedFiles,
    artifacts: Option<&Path>,
) -> Result<()> {
    let (temporary, artifacts) = evidence_paths(root, artifacts)?;
    if temporary.starts_with(package) || artifacts.as_ref().is_some_and(|p| p.starts_with(package))
    {
        return Err("Expected temporary and evidence paths outside the SDK package".into());
    }
    if env::var_os("GITHUB_SHA").is_some_and(|sha| sha != source) {
        return Err("Checkout differs from Actions source".into());
    }
    let node = executable("node")?;
    let npm = executable("npm")?;
    let mut command = Command::new(&node);
    for (name, _) in env::vars_os() {
        if ["NPM_", "npm_", "NODE_", "PLAYWRIGHT_", "DYLD_"]
            .iter()
            .any(|prefix| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
        {
            command.env_remove(name);
        }
    }
    let path = env::join_paths([
        node.parent().ok_or("Expected the Node binary directory")?,
        Path::new("/usr/bin"),
        Path::new("/bin"),
        Path::new("/usr/sbin"),
        Path::new("/sbin"),
    ])?;
    Err(command
        .env("PATH", path)
        .arg(root.join("distribution/run_browser_acceptance.mjs"))
        .arg(
            json!({
                "packageDirectory": serde_json::to_value(package)?,
                "temporary": serde_json::to_value(temporary)?,
                "source": source,
                "nodePin": pin(root, "mise.toml", "vars", "web_node_version")?,
                "npm": serde_json::to_value(npm)?,
                "expected": verified.source_revision,
                "provenanceSHA256": verified.provenance_sha256,
                "artifacts": serde_json::to_value(artifacts)?,
                "verifier": serde_json::to_value(env::current_exe()?)?,
            })
            .to_string(),
        )
        .exec()
        .into())
}

pub(crate) fn browser(options: &[OsString]) -> Result<()> {
    let args = Browser::parse_from(
        std::iter::once(OsStr::new("check-web-browser"))
            .chain(options.iter().map(OsString::as_os_str)),
    );
    let root = env::current_dir()?.canonicalize()?;
    let package = args
        .package
        .unwrap_or_else(|| root.join(PACKAGE))
        .canonicalize()?;
    let (source, _) = source_identity(&root, !root.join(".git").exists())?;
    let expected = args
        .source_revision
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or(&source);
    if expected != source && args.provenance_sha256.is_none() {
        return Err("A reused SDK package needs its pinned provenance digest".into());
    }
    let verified = inspect_files(
        &package,
        Some(expected),
        args.provenance_sha256.as_deref(),
        |_| false,
    )?;
    launch_browser(
        &root,
        &source,
        &package,
        &verified,
        args.artifacts.as_deref(),
    )
}

fn unpack_snapshot(archive: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target)?;
    for entry in tar::Archive::new(File::open(archive)?).entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        if !(kind.is_file() || kind.is_dir()) || !entry.unpack_in(target)? {
            return Err("Expected ordinary files and directories in the Git source archive".into());
        }
    }
    Ok(())
}

fn compare_snapshots(source: &Path, other: &Path, options: Reproduce) -> Result<()> {
    let (revision, fingerprint) = source_identity(source, true)?;
    let other = other.canonicalize()?;
    for snapshot in [source, &other] {
        build_package(
            snapshot,
            &snapshot.join(PACKAGE),
            &revision,
            fingerprint.as_deref(),
        )?;
    }
    let package = source.join(PACKAGE);
    // Each producer rechecks its input hashes, including the verifier sources,
    // and verifies its published payload. Receipt equality covers both.
    let comparison = compare_provenance(&package, &other.join(PACKAGE))?;
    println!(
        "Web SDK {revision} reproduced all {} package files. Wasm SHA-256 {}",
        comparison.file_count, comparison.wasm_sha256,
    );
    if options.reproduce_only {
        return Ok(());
    }
    let verified = check_consumer(
        source,
        &package,
        false,
        true,
        Some((&revision, &comparison.provenance_sha256)),
    )?;
    launch_browser(
        source,
        &revision,
        &package,
        &verified,
        options.artifacts.as_deref(),
    )
}

pub(crate) fn reproduce(options: &[OsString]) -> Result<()> {
    let mut options = Reproduce::parse_from(
        std::iter::once(OsStr::new("check-web-distribution"))
            .chain(options.iter().map(OsString::as_os_str)),
    );
    let root = env::current_dir()?.canonicalize()?;
    if let Some(other) = options.compare_snapshots.take() {
        return compare_snapshots(&root, &other, options);
    }
    let (revision, _) = source_identity(&root, false)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("pointer-web-reproducibility-");
    let scratch = if options.reproduce_only {
        builder.tempdir()?
    } else {
        let (temporary, artifacts) = evidence_paths(&root, options.artifacts.as_deref())?;
        options.artifacts = artifacts;
        builder.tempdir_in(temporary)?
    };
    // Finish waiting for the foreground subprocess to exit before removing its files.
    // SAFETY: The handler has the C signal ABI and only stores to a lock-free atomic.
    if unsafe { libc::signal(libc::SIGINT, interrupt as *const () as libc::sighandler_t) }
        == libc::SIG_ERR
    {
        return Err(io::Error::last_os_error().into());
    }
    let archive = scratch.path().join("source.tar");
    checked(
        git(&root)?
            .args(["archive", "--format=tar", &revision])
            .stdout(File::create(&archive)?),
    )?;
    let source = scratch.path().join("sdk");
    let other = scratch
        .path()
        .join("nested path with spaces/pointer-gestures");
    for snapshot in [&source, &other] {
        unpack_snapshot(&archive, snapshot)?;
    }
    let mut compare = Command::new("cargo");
    repository_environment(&mut compare)?;
    for name in ["CARGO_MAKEFLAGS", "MAKEFLAGS", "MFLAGS", SOURCE_FINGERPRINT] {
        compare.env_remove(name);
    }
    compare
        .current_dir(&source)
        .env(SOURCE_COMMIT, &revision)
        .args([
            "run",
            "--locked",
            "--offline",
            "--manifest-path",
            "distribution/web-package/Cargo.toml",
            "--features",
            "producer",
            "--target",
            "host-tuple",
            "--target-dir",
            "target/web-package",
            "--",
            "reproduce",
            "--compare-snapshots",
        ])
        .arg(other);
    if options.reproduce_only {
        compare.arg("--reproduce-only");
    } else {
        compare.arg("--artifacts").arg(
            options
                .artifacts
                .unwrap_or_else(|| scratch.path().join("evidence")),
        );
    }
    if INTERRUPTED.load(Ordering::Relaxed) {
        return Err("Web SDK reproducibility check was interrupted".into());
    }
    checked(&mut compare)?;
    if INTERRUPTED.load(Ordering::Relaxed) {
        return Err("Web SDK reproducibility check was interrupted".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn captured_archives_require_valid_git_and_optional_workspace_identities() -> Result<()> {
        let revision = "a".repeat(40);
        let fingerprint = "b".repeat(64);
        assert_eq!(captured_identity(None, None)?, None);
        assert_eq!(
            captured_identity(Some(revision.clone().into()), None)?,
            Some((revision.clone(), None))
        );
        assert_eq!(
            captured_identity(
                Some(revision.clone().into()),
                Some(fingerprint.clone().into())
            )?,
            Some((revision.clone(), Some(fingerprint.clone())))
        );
        assert!(captured_identity(None, Some(fingerprint.into())).is_err());
        assert!(captured_identity(Some(revision.into()), Some("invalid".into())).is_err());
        assert!(captured_identity(Some("invalid".into()), None).is_err());
        Ok(())
    }

    #[test]
    fn evidence_rejects_aliases_into_source() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let source = root.join("source");
        fs::create_dir(&source)?;
        symlink(&source, root.join("alias"))?;
        assert!(outside(&root.join("alias/new/evidence"), &source).is_err());
        assert!(outside(Path::new("evidence"), &source).is_err());
        assert_eq!(
            outside(&root.join("new/evidence"), &source)?,
            root.join("new/evidence")
        );
        Ok(())
    }

    #[test]
    fn archive_rejects_link_entries() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("source.tar");
        let mut tar = tar::Builder::new(File::create(&archive)?);
        let mut link = tar::Header::new_ustar();
        link.set_entry_type(tar::EntryType::Symlink);
        link.set_size(0);
        tar.append_link(&mut link, "alias", "../outside")?;
        tar.finish()?;
        let target = temp.path().join("snapshot");
        assert!(unpack_snapshot(&archive, &target).is_err());
        assert!(!target.join("alias").is_symlink());
        Ok(())
    }
}
