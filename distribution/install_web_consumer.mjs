/** Install the generated Web SDK through an offline npm tarball. */
import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";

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
