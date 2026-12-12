/** Install the generated Web SDK through an offline npm tarball. */
import assert from "node:assert/strict";
import { hash } from "node:crypto";
import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { join, relative, sep } from "node:path";

export async function readWebPackageReceipt(directory) {
  const bytes = await readFile(join(directory, "provenance.json"));
  const provenance = JSON.parse(bytes);
  assert.equal(provenance.schemaVersion, 2, "Unsupported Web SDK provenance schema");
  assert.match(provenance.sourceRevision, /^[a-f0-9]{40}$/, "Invalid Web SDK source revision");
  const { outputs } = provenance;
  assert.ok(outputs && typeof outputs === "object" && !Array.isArray(outputs), "Invalid Web SDK outputs");
  assert.ok(!Object.hasOwn(outputs, "provenance.json"), "Provenance cannot hash itself");
  return { bytes, provenance };
}

export async function verifyWebPackageFiles(directory, receipt, { retain = [] } = {}) {
  const { outputs } = receipt.provenance;
  const files = new Set();
  for (const entry of await readdir(directory, { recursive: true, withFileTypes: true })) {
    if (entry.isDirectory()) continue;
    const name = relative(directory, join(entry.parentPath, entry.name)).split(sep).join("/");
    assert.ok(entry.isFile(), `Invalid Web SDK package member: ${name}`);
    files.add(name);
  }
  assert.deepEqual(files, new Set(["provenance.json", ...Object.keys(outputs)]), "Web SDK package inventory differs from provenance");
  assert.deepEqual(await readFile(join(directory, "provenance.json")), receipt.bytes);
  const requested = new Set(retain);
  const verified = new Map();
  for (const [name, checksum] of Object.entries(outputs)) {
    const bytes = await readFile(join(directory, name));
    assert.equal(hash("sha256", bytes), checksum, name);
    if (requested.has(name)) verified.set(name, { bytes, sha256: checksum });
  }
  assert.equal(verified.size, requested.size, "Missing verified package assets");
  return verified;
}

export async function installWebConsumer(work, directory, name, npm) {
  const packed = join(work, "packed");
  const consumer = join(work, "consumer");
  await Promise.all([mkdir(packed), mkdir(consumer)]);
  const [archive] = JSON.parse(npm([
    "pack", "--ignore-scripts", "--offline", "--json", "--pack-destination", packed,
  ], directory));
  assert.equal(archive.name, "@naviapps/pointer-gestures");
  const tarball = join(packed, archive.filename);
  await writeFile(join(consumer, "package.json"), JSON.stringify({ name, private: true, type: "module" }));
  npm([
    "install", "--ignore-scripts", "--offline", "--no-audit", "--no-fund", "--package-lock=false", tarball,
  ], consumer);
  return { archive, tarball, consumer, installed: join(consumer, "node_modules", archive.name) };
}
