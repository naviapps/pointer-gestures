/** Install the generated Web SDK through an offline npm tarball. */
import assert from "node:assert/strict";
import { hash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { isAbsolute, join, relative, resolve, sep } from "node:path";

export async function readWebPackageReceipt(directory) {
  const bytes = await readFile(join(directory, "provenance.json"));
  return { bytes, provenance: JSON.parse(bytes) };
}

export async function verifyInstalledWebConsumer(directory, installed, receipt, { compareSource = false, retain = [] } = {}) {
  assert.deepEqual(await readFile(join(installed, "provenance.json")), receipt.bytes);
  assert.deepEqual(await readFile(join(installed, "SHA256SUMS")), await readFile(join(directory, "SHA256SUMS")));
  const requested = new Set(retain);
  const verified = new Map();
  for (const [name, checksum] of Object.entries(receipt.provenance.outputs)) {
    const target = resolve(installed, name);
    const path = relative(installed, target);
    assert.ok(path && path !== ".." && !path.startsWith(`..${sep}`) && !isAbsolute(path), `Invalid package output path: ${name}`);
    const bytes = await readFile(target);
    assert.equal(hash("sha256", bytes), checksum, name);
    if (compareSource) assert.deepEqual(bytes, await readFile(join(directory, path)));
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
