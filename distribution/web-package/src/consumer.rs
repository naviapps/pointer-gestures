use pointer_gestures_web_package::{Result, WASM, inspect_files, validate_wasm};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::acceptance::executable;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Installed {
    tarball: PathBuf,
    consumer: PathBuf,
    installed: PathBuf,
    packed_files: Vec<String>,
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
) -> Result<()> {
    let package = std::path::absolute(package)?;
    let verified = inspect_files(&package, None, None, |name| name == WASM)?;
    validate_wasm(&verified.files[WASM])?;
    let provenance: Value = serde_json::from_slice(&verified.provenance)?;
    let node = executable("node")?;
    let npm = env::var_os("NPM_BIN").unwrap_or_else(|| "npm".into());
    let compiler = env::var_os("TSC_BIN").unwrap_or_else(|| "tsc".into());
    let inherited_path = env::var_os("PATH").unwrap_or_default();
    let scratch = tempfile::Builder::new()
        .prefix("pointer-web-consumer-")
        .tempdir()?;
    let work = scratch.path();
    let empty_path = work.join("empty-path");
    let user_config = work.join("npmrc");
    let global_config = work.join("global-npmrc");
    fs::create_dir(&empty_path)?;
    fs::write(&user_config, "")?;
    fs::write(&global_config, "")?;
    let isolated = |program: &OsStr, directory: &Path, path: &OsStr| {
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
    };
    let offline = |program: &OsStr, directory: &Path| {
        let mut command = isolated(program, directory, &inherited_path);
        command
            .env("npm_config_userconfig", &user_config)
            .env("npm_config_globalconfig", &global_config)
            .env("npm_config_cache", work.join("cache"))
            .env("npm_config_registry", "http://127.0.0.1:9/")
            .env("npm_config_offline", "true");
        command
    };
    let compiler_version =
        String::from_utf8(command_output(offline(&compiler, work).arg("--version"))?)?;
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
        tarball,
        consumer,
        installed,
        packed_files,
    } = serde_json::from_slice(&command_output(
        offline(node.as_os_str(), work)
            .env("NPM_BIN", &npm)
            .arg(root.join("distribution/install_web_consumer.mjs"))
            .args([work, &package]),
    )?)?;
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
    let type_trace = command_output(offline(&compiler, &consumer).args([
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
    let runtime = || isolated(node.as_os_str(), &consumer, empty_path.as_os_str());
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
    let npm_version =
        String::from_utf8(command_output(offline(&npm, &consumer).arg("--version"))?)?;
    println!(
        "{}",
        json!({
            "result": "passed",
            "sourceRevision": verified.source_revision,
            "node": node_version.trim(),
            "npm": npm_version.trim(),
            "tarballSHA256": hex::encode(Sha256::digest(fs::read(tarball)?)),
            "packedFiles": packed_files,
            "declarationExport": "index.d.ts resolved, byte-checked and compiled from the installed package",
            "typeScript": type_script,
            "consumer": result,
        }),
    );
    Ok(())
}
