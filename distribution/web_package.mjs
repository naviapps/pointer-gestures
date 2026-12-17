/** Verify a complete Web SDK package without executing its runtime modules. */
import { execFile } from "node:child_process";
import { hash } from "node:crypto";
import { constants } from "node:fs";
import { open, realpath } from "node:fs/promises";
import { isAbsolute, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";

const run = promisify(execFile);
const tool = "pointer-gestures-web-package";
const receiptName = "provenance.json";
const wasmName = "pointer_gestures_wasm_bg.wasm";
// Bound Node's reads independently if a file changes after the native check.
const maxFileBytes = 16 * 1024 * 1024;
const maxVerifierOutput = 5 * 1024 * 1024;
const root = resolve(import.meta.dirname, "..");
let build;

export function buildWebPackageVerifier() {
  build ??= (async () => {
    const manifest = await realpath(join(root, "distribution/web-package/Cargo.toml"));
    const targetDirectory = join(root, "target/web-package");
    const { stdout } = await run("cargo", [
      "build", "--locked", "--offline", "--manifest-path", manifest,
      "--target", "host-tuple", "--target-dir", targetDirectory, "--message-format=json-render-diagnostics",
    ], { cwd: root });
    const executable = stdout.trim().split("\n").map((line) => JSON.parse(line)).find(
      (message) => message.reason === "compiler-artifact" && message.manifest_path === manifest
        && message.target.name === tool && message.target.kind.includes("bin"),
    )?.executable;
    if (!executable || !isAbsolute(executable)) {
      throw new Error("Cargo did not report the Web SDK verifier executable");
    }
    return executable;
  })();
  return build;
}

async function runVerifier(verifier, command, directory, ...args) {
  if (!isAbsolute(verifier)) throw new Error("Expected an absolute Web SDK verifier path");
  const { stdout } = await run(verifier, [command, resolve(directory), ...args], {
    maxBuffer: maxVerifierOutput,
  });
  return JSON.parse(stdout);
}

async function readVerified(directory, name, expected) {
  if (typeof expected !== "string") throw new Error(`Package is missing ${name}`);
  const file = await open(join(directory, name), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const stat = await file.stat();
    if (!stat.isFile() || stat.size > maxFileBytes) throw new Error(`Invalid package file: ${name}`);
    const buffer = Buffer.allocUnsafe(stat.size + 1);
    let offset = 0;
    while (offset < buffer.length) {
      const { bytesRead } = await file.read(buffer, offset, buffer.length - offset);
      if (bytesRead === 0) break;
      offset += bytesRead;
    }
    const bytes = buffer.subarray(0, stat.size);
    if (offset !== bytes.length || hash("sha256", bytes) !== expected) {
      throw new Error(`Package checksum mismatch: ${name}`);
    }
    return bytes;
  } finally {
    await file.close();
  }
}

function pinArgument(value) {
  if (value === undefined) return "-";
  if (typeof value !== "string" || value === "-") {
    throw new Error("Prepared SDK does not match its pinned revision or manifest");
  }
  return value;
}

export async function inspectWebPackage(directory, pin = {}, { fileNames, verifier } = {}) {
  directory = resolve(directory);
  const { provenance, summary } = await runVerifier(
    verifier ?? await buildWebPackageVerifier(), "verify", directory,
    pinArgument(pin.sourceRevision), pinArgument(pin.provenanceSha256),
  );
  const expected = new Map(Object.entries(provenance.outputs));
  expected.set(receiptName, summary.provenanceSha256);
  const wasm = await readVerified(directory, wasmName, expected.get(wasmName));
  if (!WebAssembly.validate(wasm)) throw new Error("Invalid SDK WebAssembly binary");

  const files = new Map();
  for (const name of fileNames ?? expected.keys()) {
    files.set(name, name === wasmName ? wasm : await readVerified(directory, name, expected.get(name)));
  }
  return { files, provenance, summary };
}

async function main() {
  const [command, directory, verifier, digest, ...extra] = process.argv.slice(2);
  if (command === "build" && !directory) return await buildWebPackageVerifier();
  if (directory && !extra.length) {
    if (command === "inventory" && digest === undefined) {
      return await runVerifier(verifier ?? await buildWebPackageVerifier(), command, directory);
    }
    if (command === "verify") {
      return (await inspectWebPackage(directory, { provenanceSha256: digest }, { verifier, fileNames: [] })).provenance;
    }
  }
  throw new Error("Usage: node web_package.mjs inventory|verify DIRECTORY");
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  try {
    console.log(JSON.stringify(await main()));
  } catch (error) {
    console.error(`Web SDK: ${error.stderr?.trim() || error.message}`);
    process.exitCode = 1;
  }
}
