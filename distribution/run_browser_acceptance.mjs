/** Real browser acceptance of an exact installed SDK in an isolated temporary client. */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { hash } from "node:crypto";
import { closeSync, existsSync, openSync } from "node:fs";
import { cp, mkdtemp, mkdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { installWebConsumer, readWebPackageReceipt, verifyWebPackageFiles } from "./install_web_consumer.mjs";

const root = await realpath(resolve(import.meta.dirname, ".."));
const fixture = join(root, "fixtures", "acceptance", "browser");
const sha = (bytes) => hash("sha256", bytes);
const json = async (path, value) => writeFile(path, JSON.stringify(value, null, 2) + "\n");
const readJSON = async (path) => JSON.parse(await readFile(path, "utf8"));

async function run(command, args, { cwd, env, log, timeout }) {
  const descriptor = openSync(log, "wx");
  try {
    const child = spawn(command, args, {
      cwd, env, detached: true, stdio: ["ignore", descriptor, descriptor],
    });
    const signalGroup = (signal) => {
      try {
        if (child.pid) process.kill(-child.pid, signal);
      } catch (error) {
        if (error.code !== "ESRCH") throw error;
      }
    };
    let stopped, escalation;
    const stop = (reason) => {
      if (stopped) return;
      stopped = reason;
      signalGroup("SIGTERM");
      escalation = setTimeout(() => signalGroup("SIGKILL"), 5000);
    };
    const interrupted = () => stop("Command was interrupted");
    process.once("SIGINT", interrupted);
    process.once("SIGTERM", interrupted);
    const deadline = setTimeout(() => stop(`Command exceeded ${timeout / 1000}s`), timeout);
    let succeeded = false;
    try {
      const code = await new Promise((accept, reject) => {
        child.once("error", reject);
        child.once("close", accept);
      });
      if (stopped) throw new Error(`${stopped}. See ${log}`);
      assert.equal(code, 0, `Command failed. See ${log}`);
      succeeded = true;
    } finally {
      clearTimeout(deadline);
      clearTimeout(escalation);
      process.off("SIGINT", interrupted);
      process.off("SIGTERM", interrupted);
      if (!succeeded) signalGroup("SIGKILL");
    }
  } finally {
    closeSync(descriptor);
  }
}

async function verifyBrowser({ packageDirectory, temporary, source, nodePin, npm, expected, digest, artifacts }) {
  assert.equal(process.platform + "/" + process.arch, "darwin/arm64", "Browser acceptance requires macOS ARM64");
  assert.equal(process.version, "v" + nodePin, "Expected the pinned Node version");
  for (const revision of [source, expected]) {
    assert.match(revision, /^[a-f0-9]{40}$/, "Expected immutable fixture and SDK source identities");
  }
  assert.ok(expected === source || digest, "A reused SDK package needs its pinned provenance digest");
  const packageReceipt = await readWebPackageReceipt(packageDirectory);
  assert.equal(packageReceipt.provenance.sourceRevision, expected, "SDK package source differs");
  const provenanceSHA256 = sha(packageReceipt.bytes);
  if (digest) assert.equal(provenanceSHA256, digest, "SDK package provenance differs");
  await verifyWebPackageFiles(packageDirectory, packageReceipt);

  const output = join(artifacts || await mkdtemp(join(temporary, "pointer-browser-evidence-")), "web-browser");
  await mkdir(resolve(output, ".."), { recursive: true });
  await mkdir(output);
  console.log("Browser acceptance evidence: " + output);
  const version = { node: process.version };
  const receipt = {
    fixtureSourceRevision: source, sdkSourceRevision: expected, packageProvenanceSHA256: provenanceSHA256,
    versions: version, result: "failed",
  };
  const runtimes = [process.execPath, npm];
  const runtimeHashes = () => Promise.all(runtimes.map(async (path) => sha(await readFile(path))));
  const before = await runtimeHashes();
  const work = await mkdtemp(join(temporary, "pointer-browser-"));
  try {
    const tooling = join(work, "tooling");
    await mkdir(tooling);
    await Promise.all(["package.json", "package-lock.json"].map((name) => cp(join(fixture, name), join(tooling, name))));
    const env = {
      ...process.env,
      NPM_BIN: npm,
      TMPDIR: work,
      npm_config_userconfig: join(work, "npmrc"),
      npm_config_globalconfig: join(work, "global-npmrc"),
      npm_config_cache: join(work, "npm-cache"),
      npm_config_registry: "https://registry.npmjs.org/",
      npm_config_fetch_retries: "1",
      npm_config_fetch_timeout: "60000",
      PLAYWRIGHT_BROWSERS_PATH: join(work, "browsers"),
    };
    await Promise.all([env.npm_config_userconfig, env.npm_config_globalconfig].map((path) => writeFile(path, "")));
    version.npm = execFileSync(npm, ["--version"], { cwd: tooling, env, encoding: "utf8", timeout: 10000 }).trim();
    assert.equal(version.npm, "11.20.0", "Expected the pinned npm version");
    await run(npm, ["ci", "--ignore-scripts", "--no-audit", "--no-fund"], {
      cwd: tooling, env: { ...env, PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD: "1" }, log: join(output, "npm-ci.log"), timeout: 180000,
    });
    const specification = await readJSON(join(tooling, "package.json"));
    const playwright = specification.devDependencies.playwright;
    const installed = join(tooling, "node_modules");
    for (const name of ["playwright", "playwright-core"]) {
      assert.equal((await readJSON(join(installed, name, "package.json"))).version, playwright);
    }
    const descriptors = await readJSON(join(installed, "playwright-core", "browsers.json"));
    const chromium = descriptors.browsers.find((item) => item.name === "chromium");
    assert.equal(chromium?.revision, specification.browserGate.chromiumRevision);
    assert.equal(chromium.browserVersion, specification.browserGate.chromiumVersion);
    await run(process.execPath, [join(installed, "playwright", "cli.js"), "install", "--no-shell", "chromium"], {
      cwd: tooling, env, log: join(output, "chromium-install.log"), timeout: 300000,
    });

    const browserResult = join(work, "browser-result.json");
    try {
      await run(process.execPath, [import.meta.filename, "--fixture", packageDirectory, work, output, provenanceSHA256], {
        cwd: root, env, log: join(output, "browser.log"), timeout: 180000,
      });
    } finally {
      if (existsSync(browserResult)) Object.assign(receipt, await readJSON(browserResult));
    }
    assert.equal(receipt.result, "passed", "Browser fixture did not finish");
  } catch (error) {
    receipt.result = "failed";
    receipt.error = String(error);
    throw error;
  } finally {
    try {
      receipt.runtimesUnchanged = (await runtimeHashes()).every((value, index) => value === before[index]);
      assert.ok(receipt.runtimesUnchanged, "Browser runtime executables changed");
    } catch (error) {
      receipt.result = "failed";
      receipt.error = String(error);
      throw error;
    } finally {
      try {
        await json(join(output, "browser-consumer.json"), receipt);
      } finally {
        await rm(work, { recursive: true, force: true });
      }
    }
  }
}

async function runFixture(packageDirectory, work, output, packageProvenanceSHA256) {
  const tooling = join(work, "tooling");
  const specification = await readJSON(join(tooling, "package.json"));
  const npm = (args, cwd) => execFileSync(process.env.NPM_BIN, args, {
    cwd,
    env: { ...process.env, npm_config_offline: "true", npm_config_registry: "http://127.0.0.1:9/" },
    encoding: "utf8",
    timeout: 60000,
    stdio: ["ignore", "pipe", "inherit"],
  });
  const packageReceipt = await readWebPackageReceipt(packageDirectory);
  assert.equal(sha(packageReceipt.bytes), packageProvenanceSHA256, "Web SDK provenance differs from the verified package");
  const { tarball, consumer, installed } = await installWebConsumer(
    work, packageDirectory, "pointer-browser-consumer", npm,
  );
  const sdkContentTypes = {
    "index.js": "text/javascript",
    "pointer_gestures_wasm.js": "text/javascript",
    "pointer_gestures_wasm_bg.wasm": "application/wasm",
  };
  const verified = await verifyWebPackageFiles(installed, packageReceipt, {
    retain: Object.keys(sdkContentTypes),
  });
  const resources = new Map();
  for (const [route, filename, contentType] of [
    ["/", "index.html", "text/html; charset=utf-8"],
    ["/consumer.mjs", "consumer.mjs", "text/javascript"],
  ]) {
    const path = join(consumer, filename);
    await cp(join(fixture, filename), path);
    const bytes = await readFile(path);
    resources.set(route, { bytes, sha256: sha(bytes), contentType });
  }
  for (const [name, contentType] of Object.entries(sdkContentTypes)) {
    resources.set("/sdk/" + name, { ...verified.get(name), contentType });
  }
  const { chromium } = await import(pathToFileURL(join(tooling, "node_modules/playwright/index.mjs")));
  const executable = await realpath(chromium.executablePath());
  assert.ok(!relative(await realpath(process.env.PLAYWRIGHT_BROWSERS_PATH), executable).startsWith(".."));
  const served = [];
  const server = createServer((request, response) => {
    const resource = resources.get(request.url);
    if (!resource || request.method !== "GET") {
      response.writeHead(404).end();
      return;
    }
    const { bytes, sha256, contentType } = resource;
    served.push({ path: request.url, sha256, bytes: bytes.length });
    response.writeHead(200, { "Content-Type": contentType, "Cache-Control": "no-store" }).end(bytes);
  });
  let browser;
  const results = [];
  const receipt = {
    result: "failed",
    tarballSHA256: sha(await readFile(tarball)),
    playwright: specification.devDependencies.playwright,
    chromiumRevision: specification.browserGate.chromiumRevision,
    browserExecutableSHA256: sha(await readFile(executable)),
    views: results,
  };
  await new Promise((accept, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", accept);
  });
  const origin = `http://127.0.0.1:${server.address().port}`;
  const timer = setTimeout(() => {
    receipt.timedOut = true;
    receipt.result = "failed";
    void browser?.close().catch(() => {});
  }, 120000);

  async function snapshot(page) {
    return page.evaluate(() => window.pointerConsumer.snapshot());
  }

  async function drag(page) {
    const box = await page.locator("#gesture").boundingBox();
    assert.ok(box && box.width > 250 && box.height > 100);
    await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.25);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.65, { steps: 5 });
    await page.mouse.move(box.x + box.width + 12, box.y + box.height * 0.65, { steps: 8 });
    await page.mouse.up();
  }

  try {
    browser = await chromium.launch({ headless: true, channel: "chromium", timeout: 30000 });
    receipt.chromiumVersion = browser.version();
    assert.equal(browser.version(), specification.browserGate.chromiumVersion);
    for (const [name, viewport] of [["desktop", { width: 1000, height: 760 }], ["narrow", { width: 390, height: 844 }]]) {
      const record = { name, viewport, result: "failed", console: [], pageErrors: [], requestFailures: [], responses: [], screenshots: [] };
      results.push(record);
      const context = await browser.newContext({ viewport, locale: "en-US", serviceWorkers: "block" });
      await context.tracing.start({ screenshots: true, snapshots: true, sources: false });
      const page = await context.newPage();
      page.setDefaultTimeout(15000);
      page.setDefaultNavigationTimeout(15000);
      page.on("console", (message) => {
        if (["error", "warning"].includes(message.type())) record.console.push({ type: message.type(), text: message.text() });
      });
      page.on("pageerror", (error) => record.pageErrors.push(String(error)));
      page.on("requestfailed", (request) => record.requestFailures.push({ url: request.url(), failure: request.failure() }));
      page.on("response", (response) => record.responses.push({ url: response.url(), status: response.status(), contentType: response.headers()["content-type"] }));
      await context.route("**/*", (route) => route.request().url().startsWith(origin + "/") ? route.continue() : route.abort("blockedbyclient"));
      const screenshot = async (stage) => {
        const filename = `${name}-${stage}.png`;
        const bytes = await page.screenshot({ path: join(output, filename), fullPage: false });
        record.screenshots.push({ path: filename, sha256: sha(bytes), bytes: bytes.length });
      };
      try {
        await page.goto(origin + "/", { waitUntil: "networkidle" });
        assert.equal(page.url(), origin + "/");
        assert.equal(await page.title(), "Pointer Gestures standalone browser acceptance");
        await page.waitForFunction(() => window.pointerConsumer?.snapshot().ready === true);
        assert.equal(await page.locator("h1").innerText(), "Pointer Gestures standalone consumer");
        assert.equal(await page.locator("#status").innerText(), "Ready");
        assert.equal(await page.locator("vite-error-overlay, nextjs-portal, #webpack-dev-server-client-overlay, #vite-error-overlay").count(), 0);
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
        record.initial = await snapshot(page);
        assert.equal(record.initial.paintedPixels, 0);
        await screenshot("ready");
        await drag(page);
        await page.waitForFunction(() => window.pointerConsumer.snapshot().lostCapture === 1);
        record.matched = await snapshot(page);
        assert.equal(record.matched.trustedInput, true);
        assert.equal(record.matched.capturedOnDown, true);
        assert.equal(record.matched.gotCapture, 1);
        assert.equal(record.matched.lostCapture, 1);
        assert.equal(record.matched.hasCapture, false);
        assert.equal(record.matched.releasedOutside, true);
        assert.equal(record.matched.activePointer, null);
        assert.equal(record.matched.matches, 1);
        assert.equal(record.matched.update.matchId, 42);
        assert.equal(record.matched.update.active, false);
        assert.equal(record.matched.update.lastSession.outcome, "matched");
        assert.equal(record.matched.update.lastSession.captured, true);
        assert.deepEqual(record.matched.update.trace.directions, ["down", "right"]);
        assert.equal(record.matched.traceFrozen, true);
        assert.ok(record.matched.commandCount > 2 && record.matched.paintedPixels > 200);
        assert.equal(record.matched.status, "Matched 42 · down → right");
        await screenshot("matched");
        await page.getByRole("button", { name: "Dispose session" }).click();
        record.disposed = await snapshot(page);
        assert.equal(record.disposed.disposed, true);
        assert.equal(record.disposed.disposalRejected, true);
        assert.equal(record.disposed.retainedTraceAfterDisposal, true);
        assert.equal(record.disposed.hasCapture, false);
        await drag(page);
        record.afterDisposalInput = await snapshot(page);
        assert.deepEqual(record.afterDisposalInput, record.disposed);
        await screenshot("disposed");
        assert.deepEqual(record.console, []);
        assert.deepEqual(record.pageErrors, []);
        assert.deepEqual(record.requestFailures, []);
        assert.ok(record.responses.every((response) => response.status === 200));
        assert.ok(record.responses.some((response) => response.url === origin + "/sdk/pointer_gestures_wasm_bg.wasm" && response.contentType === "application/wasm"));
        record.result = "passed";
      } catch (error) {
        record.error = String(error.stack ?? error);
        await screenshot("failure").catch(() => {});
        throw error;
      } finally {
        try {
          const path = `${name}-trace.zip`;
          await context.tracing.stop({ path: join(output, path) });
          const bytes = await readFile(join(output, path));
          assert.ok(bytes.length, "Browser trace is empty");
          record.trace = { path, sha256: sha(bytes), bytes: bytes.length };
        } catch (error) {
          record.traceStopError = String(error);
          record.result = "failed";
        }
        await context.close().catch((error) => {
          record.closeError = String(error);
          record.result = "failed";
        });
        await json(join(output, `${name}.json`), record);
        assert.equal(record.result, "passed", JSON.stringify(record));
      }
    }
    assert.equal(receipt.timedOut, undefined, "Browser acceptance deadline exceeded");
    receipt.result = "passed";
  } finally {
    clearTimeout(timer);
    await browser?.close().catch((error) => {
      receipt.closeError = String(error);
      receipt.result = "failed";
    });
    await new Promise((accept) => server.close(accept));
    receipt.served = served;
    await json(join(work, "browser-result.json"), receipt);
  }
  assert.equal(receipt.result, "passed");
  console.log(JSON.stringify(receipt));
}

const args = process.argv.slice(2);
if (args[0] === "--fixture") {
  await runFixture(...args.slice(1));
} else {
  await verifyBrowser(JSON.parse(args[0]));
}
