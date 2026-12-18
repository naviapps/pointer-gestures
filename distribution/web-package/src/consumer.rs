use pointer_gestures_web_package::{Result, VerifiedFiles, WASM, inspect_files, validate_wasm};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::acceptance::executable;

const PACKAGE_NAME: &str = "@naviapps/pointer-gestures";

struct Installed {
    tarball_sha256: String,
    consumer: PathBuf,
    installed: PathBuf,
    packed_files: Vec<String>,
}

#[derive(Deserialize)]
struct Archive {
    name: String,
    filename: String,
    files: Vec<ArchiveFile>,
}

#[derive(Deserialize)]
struct ArchiveFile {
    path: String,
}

fn command_output(command: &mut Command) -> Result<Vec<u8>> {
    let output = command
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        io::stderr().write_all(&output.stdout)?;
        return Err(format!("{:?} failed ({})", command.get_program(), output.status).into());
    }
    Ok(output.stdout)
}

fn npm_output(command: &mut Command, timeout: Option<Duration>) -> Result<Vec<u8>> {
    let Some(timeout) = timeout else {
        return command_output(command);
    };
    // A file lets the child finish regardless of how much stdout it writes.
    let mut stdout = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(Stdio::inherit())
        .spawn()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                return Err(format!("npm exceeded {}s", timeout.as_secs()).into());
            }
        }
    };
    stdout.rewind()?;
    let mut bytes = Vec::new();
    stdout.read_to_end(&mut bytes)?;
    if !status.success() {
        io::stderr().write_all(&bytes)?;
        return Err(format!("npm failed ({status})").into());
    }
    Ok(bytes)
}

fn isolated(program: &OsStr, directory: &Path, work: &Path, path: &OsStr) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(
            ["HOME", "CFFIXED_USER_HOME"]
                .into_iter()
                .filter_map(|name| env::var_os(name).map(|value| (name, value))),
        )
        .env("PATH", path)
        .env("TMPDIR", work)
        .current_dir(directory);
    command
}

struct OfflineClient<'a> {
    work: &'a Path,
    npm: OsString,
}

impl<'a> OfflineClient<'a> {
    fn new(work: &'a Path) -> Result<Self> {
        fs::write(work.join("npmrc"), "")?;
        fs::write(work.join("global-npmrc"), "")?;
        Ok(Self {
            work,
            npm: env::var_os("NPM_BIN").unwrap_or_else(|| "npm".into()),
        })
    }

    fn command(&self, program: &OsStr, directory: &Path) -> Command {
        let mut command = isolated(
            program,
            directory,
            self.work,
            &env::var_os("PATH").unwrap_or_default(),
        );
        command
            .env("npm_config_userconfig", self.work.join("npmrc"))
            .env("npm_config_globalconfig", self.work.join("global-npmrc"))
            .env("npm_config_cache", self.work.join("cache"))
            .env("npm_config_registry", "http://127.0.0.1:9/")
            .env("npm_config_offline", "true");
        command
    }

    fn install(&self, package: &Path, name: &str, timeout: Option<Duration>) -> Result<Installed> {
        let packed = self.work.join("packed");
        let consumer = self.work.join("consumer");
        fs::create_dir(&packed)?;
        fs::create_dir(&consumer)?;
        let [archive]: [Archive; 1] = serde_json::from_slice(&npm_output(
            self.command(&self.npm, package)
                .args([
                    "pack",
                    "--ignore-scripts",
                    "--offline",
                    "--json",
                    "--pack-destination",
                ])
                .arg(&packed),
            timeout,
        )?)?;
        if archive.name != PACKAGE_NAME
            || Path::new(&archive.filename).file_name() != Some(OsStr::new(&archive.filename))
        {
            return Err("npm did not pack the expected Pointer Gestures SDK archive".into());
        }
        let tarball = packed.join(archive.filename);
        fs::write(
            consumer.join("package.json"),
            serde_json::to_vec(&json!({ "name": name, "private": true, "type": "module" }))?,
        )?;
        npm_output(
            self.command(&self.npm, &consumer)
                .args([
                    "install",
                    "--ignore-scripts",
                    "--offline",
                    "--no-audit",
                    "--no-fund",
                    "--package-lock=false",
                ])
                .arg(&tarball),
            timeout,
        )?;
        Ok(Installed {
            tarball_sha256: hex::encode(Sha256::digest(fs::read(tarball)?)),
            installed: consumer.join("node_modules").join(PACKAGE_NAME),
            consumer,
            packed_files: archive.files.into_iter().map(|file| file.path).collect(),
        })
    }
}

pub(crate) fn install_browser(options: &[OsString]) -> Result<()> {
    let [work, package, fixture] = options else {
        return Err("Expected temporary client, package and browser fixture paths".into());
    };
    let work = std::path::absolute(Path::new(work))?;
    fs::create_dir(&work)?;
    let installed = OfflineClient::new(&work)?.install(
        Path::new(package),
        "pointer-browser-consumer",
        Some(Duration::from_secs(60)),
    )?;
    for name in ["index.html", "consumer.mjs"] {
        fs::copy(Path::new(fixture).join(name), installed.consumer.join(name))?;
    }
    serde_json::to_writer(
        io::stdout().lock(),
        &json!({
            "consumer": installed.consumer,
            "installed": installed.installed,
            "tarballSHA256": installed.tarball_sha256,
        }),
    )?;
    Ok(())
}

fn binding_tests(root: &Path, package: &Path, node: &Path) -> Result<()> {
    let mut suites = Vec::new();
    for entry in fs::read_dir(root.join("bindings/web/tests"))? {
        let path = entry?.path();
        if path
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().ends_with(b".test.mjs"))
        {
            suites.push(path);
        }
    }
    if suites.is_empty() {
        return Err("No Web binding tests found".into());
    }
    suites.sort();
    let status = Command::new(node)
        .arg("--test")
        .arg(root.join("distribution/tests/web_package.test.mjs"))
        .args(suites)
        .current_dir(root)
        .env("POINTER_GESTURES_WEB_PACKAGE", package)
        .env("POINTER_GESTURES_TEST_VERIFIER", env::current_exe()?)
        .status()?;
    if !status.success() {
        return Err(format!("Web binding tests failed ({status})").into());
    }
    Ok(())
}

pub(crate) fn check(
    root: &Path,
    package: &Path,
    types_only: bool,
    test_binding: bool,
    pin: Option<(&str, &str)>,
) -> Result<VerifiedFiles> {
    let package = std::path::absolute(package)?;
    let (revision, digest) = pin.map_or((None, None), |(revision, digest)| {
        (Some(revision), Some(digest))
    });
    let mut verified = inspect_files(&package, revision, digest, |name| name == WASM)?;
    validate_wasm(&verified.files.remove(WASM).ok_or("Missing verified Wasm")?)?;
    let provenance: Value = serde_json::from_slice(&verified.provenance)?;
    let node = executable("node")?;
    let compiler = env::var_os("TSC_BIN").unwrap_or_else(|| "tsc".into());
    let scratch = tempfile::Builder::new()
        .prefix("pointer-web-consumer-")
        .tempdir()?;
    let work = scratch.path();
    let empty_path = work.join("empty-path");
    fs::create_dir(&empty_path)?;
    let client = OfflineClient::new(work)?;
    let compiler_version = String::from_utf8(command_output(
        client.command(&compiler, work).arg("--version"),
    )?)?;
    let compiler_version = compiler_version.trim();
    let version = compiler_version
        .strip_prefix("Version ")
        .filter(|version| !version.is_empty() && !version.contains(char::is_whitespace))
        .ok_or("TypeScript compiler did not report its version")?;
    if provenance["typescript"].as_str() != Some(compiler_version) {
        return Err("Use the TypeScript compiler recorded in package provenance".into());
    }
    if test_binding {
        binding_tests(root, &package, &node)?;
    }
    let Installed {
        tarball_sha256,
        consumer,
        installed,
        packed_files,
    } = client.install(&package, "standalone-pointer-consumer", None)?;
    inspect_files(
        &installed,
        Some(&verified.source_revision),
        Some(&verified.provenance_sha256),
        |_| false,
    )?;
    let fixtures = root.join("fixtures/consumers/web");
    for name in ["consumer.mts", "tsconfig.json"] {
        fs::copy(fixtures.join("typescript").join(name), consumer.join(name))?;
    }
    let type_trace = command_output(client.command(&compiler, &consumer).args([
        "--project",
        "tsconfig.json",
        "--noEmit",
        "--pretty",
        "false",
        "--traceResolution",
        "--locale",
        "en",
    ]))?;
    let declaration = installed.join("index.d.ts").canonicalize()?;
    let resolved = format!(
        "Module name '@naviapps/pointer-gestures' was successfully resolved to '{}'",
        declaration.display(),
    );
    if !std::str::from_utf8(&type_trace)?.contains(&resolved) {
        return Err("TypeScript did not resolve the installed package declaration export".into());
    }
    let type_script = json!({
        "version": version,
        "compilerVersion": compiler_version,
        "compileExitCode": 0,
        "compileOnly": true,
        "noEmit": true,
        "installedPackage": true,
        "packageDeclarationResolved": true,
        "resolutionTraceSHA256": hex::encode(Sha256::digest(&type_trace)),
        "expectedMisuseCases": 7,
    });
    println!("POINTER_TYPESCRIPT_ACCEPTANCE {type_script}");

    // The installed client has no compiler or native-library search path.
    let runtime = || isolated(node.as_os_str(), &consumer, work, empty_path.as_os_str());
    let result: Value = if types_only {
        json!({ "run": false, "reason": "compile-only acceptance" })
    } else {
        fs::copy(
            fixtures.join("node/consumer.mjs"),
            consumer.join("consumer.mjs"),
        )?;
        serde_json::from_slice(&command_output(runtime().arg("consumer.mjs"))?)?
    };
    let node_declaration: PathBuf = serde_json::from_slice(&command_output(runtime().args([
        "--conditions=types",
        "--input-type=module",
        "--eval",
        r#"import { realpathSync } from "node:fs";
          const resolved = import.meta.resolve("@naviapps/pointer-gestures");
          console.log(JSON.stringify(realpathSync(new URL(resolved))));"#,
    ]))?)?;
    if node_declaration != declaration {
        return Err("Node did not resolve the installed package declaration export".into());
    }
    let node_version = String::from_utf8(command_output(runtime().arg("--version"))?)?;
    let npm_version = String::from_utf8(command_output(
        client.command(&client.npm, &consumer).arg("--version"),
    )?)?;
    println!(
        "{}",
        json!({
            "result": "passed",
            "sourceRevision": verified.source_revision,
            "node": node_version.trim(),
            "npm": npm_version.trim(),
            "tarballSHA256": tarball_sha256,
            "packedFiles": packed_files,
            "declarationExport": "index.d.ts resolved, byte-checked and compiled from the installed package",
            "typeScript": type_script,
            "consumer": result,
        }),
    );
    Ok(verified)
}
