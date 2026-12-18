/** Install the generated Web SDK through an offline npm tarball. */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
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

if (import.meta.main) {
  const [work, directory] = process.argv.slice(2);
  const npm = (args, cwd) => execFileSync(process.env.NPM_BIN ?? "npm", args, {
    cwd, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
  });
  const { archive, tarball, consumer, installed } = await installWebConsumer(
    work, directory, "standalone-pointer-consumer", npm,
  );
  const packedFiles = archive.files.map((entry) => entry.path);
  console.log(JSON.stringify({ tarball, consumer, installed, packedFiles }));
}
