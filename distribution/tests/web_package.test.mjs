import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { hash } from "node:crypto";
import { appendFile, mkdir, mkdtemp, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { inspectWebPackage } from "../web_package.mjs";

const verifier = fileURLToPath(new URL("../web_package.mjs", import.meta.url));
const revision = "a".repeat(40);
const wasmHeader = [0, 97, 115, 109, 1, 0, 0, 0];
const sha = (bytes) => hash("sha256", bytes);

async function fixture(t) {
  const directory = await mkdtemp(join(tmpdir(), "pointer-web-package-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const files = {
    LICENSE: "SDK license\n",
    "README.md": "SDK release\n",
    "index.js": "throw new Error('Verification must not execute this file');\n",
    "index.d.ts": "export {};\n",
    "pointer_gestures_wasm.js": "export {};\n",
    "pointer_gestures_wasm.d.ts": "export {};\n",
    "pointer_gestures_wasm_bg.wasm": Buffer.from(wasmHeader),
    "pointer_gestures_wasm_bg.wasm.d.ts": "export {};\n",
    "THIRD_PARTY_NOTICES/Rust/LICENSE-MIT": "Rust license\n",
    "package.json": JSON.stringify({
      name: "@naviapps/pointer-gestures",
      type: "module",
      main: "./index.js",
      types: "./index.d.ts",
    }),
  };
  async function seal(changes = {}) {
    for (const [name, bytes] of Object.entries(files)) {
      const path = join(directory, name);
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, bytes);
    }
    const provenance = {
      schemaVersion: 2,
      sourceRepository: "https://github.com/naviapps/pointer-gestures",
      sourceRevision: revision,
      target: "wasm32-unknown-unknown",
      outputs: Object.fromEntries(Object.entries(files).map(([name, bytes]) => [name, sha(bytes)])),
      ...changes,
    };
    await writeFile(join(directory, "provenance.json"), JSON.stringify(provenance));
    return provenance;
  }
  await seal();
  return { directory, files, seal };
}

test("verifies v2 packages without a bundled verifier and exposes exact bytes", async (t) => {
  const { directory, files, seal } = await fixture(t);
  const provenance = await seal();
  const receipt = JSON.stringify(provenance);
  const verified = await inspectWebPackage(directory, {
    sourceRevision: revision,
    provenanceSha256: sha(receipt),
  });
  assert.equal(verified.summary.fileCount, Object.keys(files).length + 1);
  assert.deepEqual(verified.files.get("provenance.json"), Buffer.from(receipt));
  const cli = (command) => JSON.parse(execFileSync(process.execPath, [verifier, command, directory]));
  assert.deepEqual(cli("inventory"), provenance.outputs);
  assert.deepEqual(cli("verify"), provenance);
});

test("verifies the bytes of a legacy bundled verifier without executing it", async (t) => {
  const { directory, files, seal } = await fixture(t);
  const name = "verify-package.mjs";
  files[name] = Buffer.from("throw new Error('Verification must not execute this file');\n");
  const provenance = await seal();
  const verified = await inspectWebPackage(directory, {
    sourceRevision: revision,
    provenanceSha256: sha(JSON.stringify(provenance)),
  });
  assert.deepEqual(verified.files.get(name), files[name]);
  await appendFile(join(directory, name), "changed\n");
  await assert.rejects(inspectWebPackage(directory, verified.summary), /checksum mismatch: verify-package\.mjs/);
});

test("binds the source revision and exact provenance bytes independently", async (t) => {
  const { directory, files, seal } = await fixture(t);
  const { summary } = await inspectWebPackage(directory);
  await assert.rejects(
    inspectWebPackage(directory, { sourceRevision: "b".repeat(40) }),
    /pinned revision or manifest/,
  );
  await appendFile(join(directory, "provenance.json"), "\n");
  await inspectWebPackage(directory, { sourceRevision: revision });
  await assert.rejects(
    inspectWebPackage(directory, { provenanceSha256: summary.provenanceSha256 }),
    /pinned revision or manifest/,
  );
  files["index.js"] = "export const changed = true;\n";
  await seal();
  await assert.rejects(inspectWebPackage(directory, summary), /pinned revision or manifest/);
});

test("refuses changed, extra and missing package files", async (t) => {
  const { directory, seal } = await fixture(t);
  await appendFile(join(directory, "index.js"), "changed\n");
  await assert.rejects(inspectWebPackage(directory), /checksum mismatch: index.js/);
  await seal();
  const extra = join(directory, "unexpected.js");
  await writeFile(extra, "extra\n");
  await assert.rejects(inspectWebPackage(directory), /Unexpected package file/);
  await rm(extra);
  await rm(join(directory, "pointer_gestures_wasm.js"));
  await assert.rejects(inspectWebPackage(directory), /Package is missing/);
});

test("checks provenance shape, package entry points and valid Wasm even after rehashing", async (t) => {
  const { directory, files, seal } = await fixture(t);
  for (const changes of [
    { sourceRepository: "https://example.invalid/unrelated-sdk" },
    { target: "aarch64-apple-darwin" },
    { sourceRevision: "mutable-main" },
    { sourceRevision: [revision] },
    { schemaVersion: 1 },
  ]) {
    await seal(changes);
    await assert.rejects(inspectWebPackage(directory), /Unexpected SDK source/);
  }
  await seal({ outputs: {} });
  await assert.rejects(inspectWebPackage(directory), /Unexpected package file/);
  for (const wasm of [Buffer.from("not wasm"), Buffer.from([...wasmHeader, 1, 255])]) {
    files["pointer_gestures_wasm_bg.wasm"] = wasm;
    await seal();
    await assert.rejects(inspectWebPackage(directory), /Invalid SDK WebAssembly/);
  }
  files["package.json"] = JSON.stringify({ ...JSON.parse(files["package.json"]), main: "./other.js" });
  await seal();
  await assert.rejects(inspectWebPackage(directory), /Unexpected SDK package identity or entry points/);
});

test("rejects unsafe paths and unlisted or invalid provenance values", async (t) => {
  const { directory, files, seal } = await fixture(t);
  for (const name of ["../outside", "/absolute", "a/../outside", "a\\outside", "C:/outside", "a//b"]) {
    await seal({ outputs: { [name]: "a".repeat(64) } });
    await assert.rejects(inspectWebPackage(directory), /Unsafe package path/);
  }
  await seal({ outputs: { "provenance.json": "a".repeat(64) } });
  await assert.rejects(inspectWebPackage(directory), /Invalid provenance output: provenance.json/);
  await seal({ outputs: { "index.js": [sha(files["index.js"])] } });
  await assert.rejects(inspectWebPackage(directory), /Invalid provenance output: index.js/);
  await seal({ outputs: { "absent.js": "a".repeat(64) } });
  await assert.rejects(inspectWebPackage(directory), /Manifest file is missing: absent.js/);
});

test("rejects symlinked directories and members", async (t) => {
  const { directory } = await fixture(t);
  const link = join(directory, "linked-package");
  await symlink(directory, link, "dir");
  await assert.rejects(inspectWebPackage(link), /without symlinks/);
  await rm(link);
  await rm(join(directory, "index.js"));
  await symlink(join(directory, "README.md"), join(directory, "index.js"));
  await assert.rejects(inspectWebPackage(directory), /symlink or special file/);
});
