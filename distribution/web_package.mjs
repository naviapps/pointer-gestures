/** Verify a complete Web SDK package without executing its runtime modules. */
import { hash } from "node:crypto";
import { lstat, readFile, readdir } from "node:fs/promises";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const repository = "https://github.com/naviapps/pointer-gestures";
const revisionPattern = /^[a-f0-9]{40}$/;
const hashPattern = /^[a-f0-9]{64}$/;
const receiptName = "provenance.json";
const requiredFiles = [
  "LICENSE",
  "README.md",
  "package.json",
  receiptName,
  "index.js",
  "index.d.ts",
  "pointer_gestures_wasm.js",
  "pointer_gestures_wasm.d.ts",
  "pointer_gestures_wasm_bg.wasm",
  "pointer_gestures_wasm_bg.wasm.d.ts",
];

function safePath(path) {
  if (
    !path || /[\\:\x00-\x1f\x7f]/.test(path)
    || path.split("/").some((part) => !part || part === "." || part === "..")
  ) {
    throw new Error(`Unsafe package path: ${JSON.stringify(path)}`);
  }
  return path;
}

function jsonObject(bytes, label) {
  let value;
  try {
    value = JSON.parse(bytes.toString("utf8"));
  } catch {
    throw new Error(`Invalid ${label} JSON`);
  }
  if (!isObject(value)) throw new Error(`Invalid ${label} JSON`);
  return value;
}

function isObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

async function packageFiles(directory) {
  const files = new Map();
  async function visit(relative = "") {
    const parent = join(directory, relative);
    if (!(await lstat(parent)).isDirectory()) {
      throw new Error(`Expected a package directory, without symlinks: ${parent}`);
    }
    for (const entry of await readdir(parent, { withFileTypes: true })) {
      const name = safePath(relative ? `${relative}/${entry.name}` : entry.name);
      const path = join(parent, entry.name);
      if (entry.isDirectory()) await visit(name);
      else if (entry.isFile() && (await lstat(path)).isFile()) {
        files.set(name, await readFile(path));
      } else throw new Error(`Package contains a symlink or special file: ${name}`);
    }
  }
  await visit();
  return files;
}

export async function inspectWebPackage(directory, pin = {}) {
  const files = await packageFiles(resolve(directory));
  for (const name of requiredFiles) {
    if (!files.has(name)) throw new Error(`Package is missing ${name}`);
  }
  if (![...files.keys()].some((name) => name.startsWith("THIRD_PARTY_NOTICES/"))) {
    throw new Error("Package is missing third-party notices");
  }

  const receipt = files.get(receiptName);
  const provenanceSha256 = hash("sha256", receipt);
  const provenance = jsonObject(receipt, "provenance");
  const { schemaVersion, sourceRepository, sourceRevision, target, outputs } = provenance;
  if (
    schemaVersion !== 2 || sourceRepository !== repository || target !== "wasm32-unknown-unknown"
    || typeof sourceRevision !== "string" || !revisionPattern.test(sourceRevision)
  ) {
    throw new Error("Unexpected SDK source repository, revision, schema or target");
  }
  if (
    (pin.sourceRevision !== undefined && pin.sourceRevision !== sourceRevision)
    || (pin.provenanceSha256 !== undefined && pin.provenanceSha256 !== provenanceSha256)
  ) {
    throw new Error("Prepared SDK does not match its pinned revision or manifest");
  }

  if (!isObject(outputs)) throw new Error("Invalid provenance outputs");
  const unlisted = new Set(files.keys());
  unlisted.delete(receiptName);
  for (const [name, expected] of Object.entries(outputs)) {
    safePath(name);
    if (name === receiptName || typeof expected !== "string" || !hashPattern.test(expected)) {
      throw new Error(`Invalid provenance output: ${name}`);
    }
    if (!unlisted.delete(name)) throw new Error(`Manifest file is missing: ${name}`);
    if (hash("sha256", files.get(name)) !== expected) {
      throw new Error(`Package checksum mismatch: ${name}`);
    }
  }
  const [extra] = unlisted;
  if (extra !== undefined) throw new Error(`Unexpected package file: ${extra}`);

  const metadata = jsonObject(files.get("package.json"), "package");
  if (
    metadata.name !== "@naviapps/pointer-gestures" || metadata.type !== "module"
    || metadata.main !== "./index.js" || metadata.types !== "./index.d.ts"
  ) {
    throw new Error("Unexpected SDK package identity or entry points");
  }
  const wasm = files.get("pointer_gestures_wasm_bg.wasm");
  if (!WebAssembly.validate(wasm)) throw new Error("Invalid SDK WebAssembly binary");

  return { files, provenance, summary: { sourceRevision, provenanceSha256, fileCount: files.size } };
}

async function run() {
  const [command, directory, ...extra] = process.argv.slice(2);
  if (directory && !extra.length) {
    if (command === "inventory") {
      const files = await packageFiles(resolve(directory));
      files.delete(receiptName);
      return Object.fromEntries([...files].map(([name, bytes]) => [name, hash("sha256", bytes)]));
    }
    if (command === "verify") {
      return (await inspectWebPackage(directory)).provenance;
    }
  }
  throw new Error("Usage: node web_package.mjs inventory|verify DIRECTORY");
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  try {
    console.log(JSON.stringify(await run()));
  } catch (error) {
    console.error(`Web SDK: ${error.message}`);
    process.exitCode = 1;
  }
}
