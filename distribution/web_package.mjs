/** Verify a complete Web SDK package without executing its runtime modules. */
import { execFile } from "node:child_process";
import { realpath } from "node:fs/promises";
import { isAbsolute, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";

const run = promisify(execFile);
const tool = "pointer-gestures-web-package";
const receiptName = "provenance.json";
const wasmName = "pointer_gestures_wasm_bg.wasm";
const maxVerifierOutput = 5 * 1024 * 1024;
const maxSnapshotOutput = maxVerifierOutput + 64 * 1024 * 1024;
const root = resolve(import.meta.dirname, "..");
let build;

export function buildWebPackageVerifier() {
  build ??= (async () => {
    const manifest = await realpath(join(root, "distribution/web-package/Cargo.toml"));
    const targetDirectory = join(root, "target/web-package");
    const { stdout } = await run("cargo", [
      "build", "--locked", "--offline", "--manifest-path", manifest,
      "--features", "producer",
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

async function runVerifier(verifier, command, directory, args = [], selected) {
  if (!isAbsolute(verifier)) throw new Error("Expected an absolute Web SDK verifier path");
  const childRun = run(verifier, [command, resolve(directory), ...args], {
    encoding: "buffer",
    maxBuffer: command === "inventory" ? maxVerifierOutput : maxSnapshotOutput,
  });
  if (selected !== undefined) {
    // A verifier that exits early reports its failure through execFile.
    childRun.child.stdin.on("error", () => {});
    childRun.child.stdin.end(JSON.stringify(selected));
  }
  const { stdout } = await childRun;
  return stdout;
}

function unpackSnapshot(bytes) {
  const headerStart = 4;
  let offset = headerStart + bytes.readUInt32LE();
  if (offset > bytes.length) throw new Error("Truncated Web SDK verifier output");
  const { provenance, summary, files } = JSON.parse(bytes.toString("utf8", headerStart, offset));
  const available = new Map();
  for (const [name, size] of files) {
    available.set(name, bytes.subarray(offset, offset + size));
    offset += size;
  }
  if (offset !== bytes.length) throw new Error("Invalid Web SDK verifier output length");
  return { provenance, summary, available };
}

function pinArgument(value) {
  if (value === undefined) return "-";
  if (typeof value !== "string" || value === "-") {
    throw new Error("Prepared SDK does not match its pinned revision or manifest");
  }
  return value;
}

export async function inspectWebPackage(directory, pin = {}, { fileNames, verifier } = {}) {
  const selection = fileNames == null ? undefined : [...fileNames];
  const selected = selection && [wasmName, ...selection.filter((name) => typeof name === "string")];
  const { provenance, summary, available } = unpackSnapshot(await runVerifier(
    verifier ?? await buildWebPackageVerifier(), selected ? "snapshot-selected" : "snapshot", directory,
    [pinArgument(pin.sourceRevision), pinArgument(pin.provenanceSha256)], selected,
  ));
  if (!WebAssembly.validate(available.get(wasmName))) throw new Error("Invalid SDK WebAssembly binary");

  const files = new Map();
  for (const name of selection ?? [...Object.keys(provenance.outputs), receiptName]) {
    if (!available.has(name)) throw new Error(`Package is missing ${name}`);
    files.set(name, available.get(name));
  }
  return { files, provenance, summary };
}

async function main() {
  const [command, directory, verifier, digest, ...extra] = process.argv.slice(2);
  if (directory && !extra.length) {
    if (command === "inventory" && digest === undefined) {
      return JSON.parse((await runVerifier(verifier ?? await buildWebPackageVerifier(), command, directory)).toString("utf8"));
    }
    if (command === "verify") {
      return (await inspectWebPackage(directory, { provenanceSha256: digest }, { verifier, fileNames: [] })).provenance;
    }
  }
  throw new Error("Usage: node web_package.mjs inventory|verify DIRECTORY");
}

const entry = process.argv[1] && await realpath(process.argv[1]).catch(() => undefined);
if (entry && pathToFileURL(entry).href === import.meta.url) {
  try {
    console.log(JSON.stringify(await main()));
  } catch (error) {
    console.error(`Web SDK: ${error.stderr?.toString().trim() || error.message}`);
    process.exitCode = 1;
  }
}
