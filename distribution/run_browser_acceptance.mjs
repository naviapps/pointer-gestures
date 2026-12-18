/** Real browser acceptance of an exact installed SDK in an isolated temporary client. */
import assert from "node:assert/strict";
import { hash } from "node:crypto";
import { readFile, realpath, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { join, relative } from "node:path";
import { pathToFileURL } from "node:url";

const sha = (bytes) => hash("sha256", bytes);
const json = async (path, value) => writeFile(path, JSON.stringify(value, null, 2) + "\n");
const readJSON = async (path) => JSON.parse(await readFile(path, "utf8"));

async function runFixture(consumer, work, output, hashes) {
  const expectedHashes = JSON.parse(hashes);
  const tooling = join(work, "tooling");
  const specification = await readJSON(join(tooling, "package.json"));
  const sdkContentTypes = {
    "index.js": "text/javascript",
    "pointer_gestures_wasm.js": "text/javascript",
    "pointer_gestures_wasm_bg.wasm": "application/wasm",
  };
  const resources = new Map();
  for (const [route, filename, contentType] of [
    ["/", "index.html", "text/html; charset=utf-8"],
    ["/consumer.mjs", "consumer.mjs", "text/javascript"],
  ]) {
    const bytes = await readFile(join(consumer, filename));
    resources.set(route, { bytes, sha256: sha(bytes), contentType });
  }
  for (const [name, contentType] of Object.entries(sdkContentTypes)) {
    const bytes = await readFile(join(consumer, "sdk", name));
    const checksum = sha(bytes);
    assert.equal(checksum, expectedHashes[name], `Staged SDK asset changed: ${name}`);
    if (contentType === "application/wasm") {
      assert.ok(WebAssembly.validate(bytes), "Invalid SDK WebAssembly binary");
    }
    resources.set("/sdk/" + name, { bytes, sha256: checksum, contentType });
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

await runFixture(...process.argv.slice(2));
