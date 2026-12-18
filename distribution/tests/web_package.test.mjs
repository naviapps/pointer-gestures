import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { hash } from "node:crypto";
import { appendFile, mkdir, mkdtemp, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { buildWebPackageVerifier, inspectWebPackage } from "../web_package.mjs";

const adapter = fileURLToPath(new URL("../web_package.mjs", import.meta.url));
const verifier = process.env.POINTER_GESTURES_TEST_VERIFIER ?? await buildWebPackageVerifier();
const inspect = (directory, pin, fileNames) => inspectWebPackage(directory, pin, { verifier, fileNames });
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
  files["0"] = Buffer.from([0, 10, 255]);
  const provenance = await seal();
  const receipt = JSON.stringify(provenance);
  const verified = await inspect(directory, {
    sourceRevision: revision,
    provenanceSha256: sha(receipt),
  });
  assert.equal(verified.summary.fileCount, Object.keys(files).length + 1);
  assert.deepEqual(verified.files.get("provenance.json"), Buffer.from(receipt));
  assert.deepEqual([...verified.files.keys()], [...Object.keys(provenance.outputs), "provenance.json"]);
  const selection = ["index.js", "0", "pointer_gestures_wasm_bg.wasm"];
  const selected = await inspect(directory, verified.summary, selection);
  assert.deepEqual([...selected.files], selection.map((name) => [name, Buffer.from(files[name])]));
  const payload = execFileSync(verifier, ["snapshot-selected", directory, revision, sha(receipt)], {
    input: JSON.stringify(selection),
  });
  const snapshot = JSON.parse(payload.toString("utf8", 4, 4 + payload.readUInt32LE()));
  assert.deepEqual(snapshot.files.map(([name]) => name), [...selection].sort());
  await assert.rejects(inspect(directory, verified.summary, ["missing"]), /Package is missing missing/);
  const cli = (command) => JSON.parse(execFileSync(process.execPath, [adapter, command, directory, verifier]));
  assert.deepEqual(cli("inventory"), provenance.outputs);
  assert.deepEqual(cli("verify"), provenance);
  await appendFile(join(directory, "LICENSE"), "changed\n");
  await assert.rejects(inspect(directory, verified.summary, selection), /checksum mismatch: LICENSE/);
});

test("executes the verifier CLI through a symlinked entry", { skip: process.platform === "win32" }, async (t) => {
  const { directory, seal } = await fixture(t);
  const provenance = await seal();
  const aliasDirectory = await mkdtemp(join(tmpdir(), "pointer-web-entry-"));
  t.after(() => rm(aliasDirectory, { recursive: true, force: true }));
  const alias = join(aliasDirectory, "verifier.mjs");
  await symlink(adapter, alias);
  assert.deepEqual(
    JSON.parse(execFileSync(process.execPath, [alias, "verify", directory, verifier])),
    provenance,
  );
});

test("verifies the bytes of a legacy bundled verifier without executing it", async (t) => {
  const { directory, files, seal } = await fixture(t);
  const name = "verify-package.mjs";
  files[name] = Buffer.from("throw new Error('Verification must not execute this file');\n");
  const provenance = await seal();
  const verified = await inspect(directory, {
    sourceRevision: revision,
    provenanceSha256: sha(JSON.stringify(provenance)),
  });
  assert.deepEqual(verified.files.get(name), files[name]);
  await appendFile(join(directory, name), "changed\n");
  await assert.rejects(inspect(directory, verified.summary), /checksum mismatch: verify-package\.mjs/);
});

test("binds the source revision and exact provenance bytes independently", async (t) => {
  const { directory, files, seal } = await fixture(t);
  const { summary } = await inspect(directory);
  await assert.rejects(
    inspect(directory, { sourceRevision: "b".repeat(40) }),
    /pinned revision or manifest/,
  );
  await appendFile(join(directory, "provenance.json"), "\n");
  await inspect(directory, { sourceRevision: revision });
  await assert.rejects(
    inspect(directory, { provenanceSha256: summary.provenanceSha256 }),
    /pinned revision or manifest/,
  );
  files["index.js"] = "export const changed = true;\n";
  await seal();
  await assert.rejects(inspect(directory, summary), /pinned revision or manifest/);
});

test("validates the Wasm body after checking its exact hash", async (t) => {
  const { directory, files, seal } = await fixture(t);
  for (const wasm of [Buffer.from("not wasm"), Buffer.from([...wasmHeader, 1, 255])]) {
    files["pointer_gestures_wasm_bg.wasm"] = wasm;
    await seal();
    await assert.rejects(inspect(directory, {}, ["index.js"]), /Invalid SDK WebAssembly/);
  }
});

test("loads receipts larger than the default child process buffer", async (t) => {
  const { directory, seal } = await fixture(t);
  const note = "a".repeat(1024 * 1024);
  await seal({ note });
  const { files, provenance } = await inspect(directory, {}, []);
  assert.equal(files.size, 0);
  assert.equal(provenance.note, note);
});
