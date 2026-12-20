use super::{catch_interrupt, evidence_paths, executable, pin, run_with_deadline};
use crate::consumer::{VerifiedInstall, command_output, install_browser};
use pointer_gestures_web_package::{Result, VerifiedFile, VerifiedFiles};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) enum BrowserPackage<'a> {
    Directory(&'a Path, &'a VerifiedFiles),
    Installed(VerifiedInstall),
}

fn command(program: &Path, path: &OsStr, work: &Path) -> Command {
    let mut command = Command::new(program);
    for (name, _) in env::vars_os() {
        if ["NPM_", "npm_", "NODE_", "PLAYWRIGHT_", "DYLD_"]
            .iter()
            .any(|prefix| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
        {
            command.env_remove(name);
        }
    }
    command
        .env("PATH", path)
        .env("TMPDIR", work)
        .env("PLAYWRIGHT_BROWSERS_PATH", work.join("browsers"))
        .current_dir(work);
    command
}

fn capture(command: &mut Command, output: &Path, timeout: Duration) -> Result<()> {
    let log = File::options().write(true).create_new(true).open(output)?;
    let result = run_with_deadline(
        command
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log),
        timeout,
    );
    match result {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("Command failed ({status}). See {}", output.display()).into()),
        Err(error) => Err(format!("{error}. See {}", output.display()).into()),
    }
}

fn npm_command(program: &Path, path: &OsStr, work: &Path) -> Command {
    let mut npm = command(program, path, work);
    npm.env("npm_config_userconfig", work.join("npmrc"))
        .env("npm_config_globalconfig", work.join("global-npmrc"))
        .env("npm_config_cache", work.join("npm-cache"))
        .env("npm_config_registry", "https://registry.npmjs.org/")
        .env("npm_config_fetch_retries", "1")
        .env("npm_config_fetch_timeout", "60000");
    npm
}

fn read_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_reader(File::open(path)?)?)
}

fn provision(
    fixture: &Path,
    work: &Path,
    output: &Path,
    npm: &mut Command,
    node: &mut Command,
) -> Result<()> {
    let tooling = work.join("tooling");
    fs::create_dir(&tooling)?;
    for name in ["package.json", "package-lock.json"] {
        fs::copy(fixture.join(name), tooling.join(name))?;
    }
    capture(
        npm.current_dir(&tooling)
            .env("PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD", "1")
            .args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"]),
        &output.join("npm-ci.log"),
        Duration::from_secs(180),
    )?;
    let specification = read_json(&tooling.join("package.json"))?;
    let playwright = specification["devDependencies"]["playwright"]
        .as_str()
        .ok_or("Expected a pinned Playwright version")?;
    let installed = tooling.join("node_modules");
    for name in ["playwright", "playwright-core"] {
        if read_json(&installed.join(name).join("package.json"))?["version"] != playwright {
            return Err(format!("Expected the pinned {name} version").into());
        }
    }
    let descriptor = read_json(&installed.join("playwright-core/browsers.json"))?;
    let chromium = descriptor["browsers"]
        .as_array()
        .and_then(|browsers| {
            browsers
                .iter()
                .find(|browser| browser["name"] == "chromium")
        })
        .ok_or("Expected the Chromium descriptor")?;
    let gate = &specification["browserGate"];
    if chromium["revision"] != gate["chromiumRevision"]
        || chromium["browserVersion"] != gate["chromiumVersion"]
    {
        return Err("Expected the pinned Chromium version and revision".into());
    }
    capture(
        node.current_dir(&tooling)
            .arg(installed.join("playwright/cli.js"))
            .args(["install", "--no-shell", "chromium"]),
        &output.join("chromium-install.log"),
        Duration::from_secs(300),
    )
}

fn stage_assets(
    fixture: &Path,
    site: &Path,
    files: BTreeMap<String, VerifiedFile>,
) -> Result<BTreeMap<String, String>> {
    let assets = site.join("sdk");
    fs::create_dir_all(&assets)?;
    let mut hashes = BTreeMap::new();
    for (name, file) in files {
        let (bytes, sha256) = file.into_parts();
        fs::write(assets.join(&name), &bytes)?;
        hashes.insert(name, sha256);
    }
    for name in ["index.html", "consumer.mjs"] {
        fs::copy(fixture.join(name), site.join(name))?;
    }
    Ok(hashes)
}

fn runtime_hashes(runtimes: [&Path; 2]) -> Result<[String; 2]> {
    let hash = |path| -> Result<String> { Ok(hex::encode(Sha256::digest(fs::read(path)?))) };
    Ok([hash(runtimes[0])?, hash(runtimes[1])?])
}

pub(super) fn launch(
    root: &Path,
    source: &str,
    sdk: BrowserPackage<'_>,
    artifacts: Option<&Path>,
) -> Result<()> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err("Browser acceptance requires macOS ARM64".into());
    }
    let (temporary, artifacts) = evidence_paths(root, artifacts)?;
    if let BrowserPackage::Directory(package, _) = sdk
        && (temporary.starts_with(package)
            || artifacts.as_ref().is_some_and(|p| p.starts_with(package)))
    {
        return Err("Expected temporary and evidence paths outside the SDK package".into());
    }
    if env::var_os("GITHUB_SHA").is_some_and(|sha| sha != source) {
        return Err("Checkout differs from Actions source".into());
    }

    let node = executable("node")?;
    let npm = executable("npm")?;
    let path = env::join_paths([
        node.parent().ok_or("Expected the Node binary directory")?,
        Path::new("/usr/bin"),
        Path::new("/bin"),
        Path::new("/usr/sbin"),
        Path::new("/sbin"),
    ])?;
    let evidence = match artifacts {
        Some(path) => {
            fs::create_dir_all(&path)?;
            path
        }
        None => tempfile::Builder::new()
            .prefix("pointer-browser-evidence-")
            .tempdir_in(&temporary)?
            .keep(),
    };
    let output = evidence.join("web-browser");
    fs::create_dir(&output)?;
    println!("Browser acceptance evidence: {}", output.display());

    catch_interrupt(libc::SIGINT)?;
    catch_interrupt(libc::SIGTERM)?;
    let scratch = tempfile::Builder::new()
        .prefix("pointer-browser-")
        .tempdir_in(&temporary)?;
    let work = scratch.path();
    let runtimes = [node.as_path(), npm.as_path()];
    let before = runtime_hashes(runtimes)?;
    let verified = match &sdk {
        BrowserPackage::Directory(_, verified) => verified,
        BrowserPackage::Installed(installed) => &installed.package,
    };
    let mut receipt = json!({
        "fixtureSourceRevision": source,
        "sdkSourceRevision": verified.source_revision,
        "packageProvenanceSHA256": verified.provenance_sha256,
        "versions": {},
        "result": "failed",
    });
    let result = (|| -> Result<()> {
        let timeout = Some(Duration::from_secs(10));
        let [platform, architecture, node_version]: [String; 3] =
            serde_json::from_slice(&command_output(
                command(&node, &path, work).args([
                    "-p",
                    "JSON.stringify([process.platform, process.arch, process.version])",
                ]),
                timeout,
            )?)?;
        if platform != "darwin" || architecture != "arm64" {
            return Err("Browser acceptance requires macOS ARM64".into());
        }
        receipt["versions"]["node"] = json!(node_version);
        if node_version != format!("v{}", pin(root, "mise.toml", "vars", "web_node_version")?) {
            return Err("Expected the pinned Node version".into());
        }

        fs::write(work.join("npmrc"), "")?;
        fs::write(work.join("global-npmrc"), "")?;
        let npm_version = String::from_utf8(command_output(
            npm_command(&npm, &path, work).arg("--version"),
            timeout,
        )?)?;
        let npm_version = npm_version.trim();
        receipt["versions"]["npm"] = json!(npm_version);
        if npm_version != pin(root, "mise.toml", "vars", "web_npm_version")? {
            return Err("Expected the pinned npm version".into());
        }

        let fixture = root.join("fixtures/acceptance/browser");
        provision(
            &fixture,
            work,
            &output,
            &mut npm_command(&npm, &path, work),
            &mut command(&node, &path, work),
        )?;
        let deadline = Instant::now() + Duration::from_secs(180);
        let installed = match sdk {
            BrowserPackage::Directory(package, verified) => {
                install_browser(&work.join("sdk"), package, verified, &npm, &path, deadline)?
            }
            BrowserPackage::Installed(installed) => installed,
        };
        receipt["tarballSHA256"] = json!(installed.tarball_sha256);
        let site = work.join("site");
        let hashes = stage_assets(&fixture, &site, installed.package.files)?;
        let browser = capture(
            command(&node, &path, work)
                .arg(root.join("distribution/run_browser_acceptance.mjs"))
                .args([&site, work, &output])
                .arg(serde_json::to_string(&hashes)?),
            &output.join("browser.log"),
            deadline.saturating_duration_since(Instant::now()),
        );
        let browser_result = work.join("browser-result.json");
        if browser_result.is_file() {
            let result = read_json(&browser_result)?;
            receipt
                .as_object_mut()
                .expect("browser receipt is an object")
                .extend(
                    result
                        .as_object()
                        .ok_or("Browser fixture result must be an object")?
                        .clone(),
                );
        }
        browser?;
        if receipt["result"] != "passed" {
            return Err("Browser fixture did not finish".into());
        }
        Ok(())
    })();
    let unchanged = runtime_hashes(runtimes).and_then(|after| {
        let unchanged = after == before;
        receipt["runtimesUnchanged"] = json!(unchanged);
        if !unchanged {
            return Err("Browser runtime executables changed".into());
        }
        Ok(())
    });
    let result = unchanged.and(result);
    if let Err(error) = &result {
        receipt["result"] = json!("failed");
        receipt["error"] = json!(error.to_string());
    }
    let mut bytes = serde_json::to_vec_pretty(&receipt)?;
    bytes.push(b'\n');
    fs::write(output.join("browser-consumer.json"), bytes)?;
    result
}
