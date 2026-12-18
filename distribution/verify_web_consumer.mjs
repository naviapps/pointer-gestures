/** Install and check a generated browser package from an isolated offline npm feed. */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { hash } from "node:crypto";
import { cp, mkdtemp, mkdir, readFile, readdir, realpath, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { installWebConsumer } from "./install_web_consumer.mjs";
import { buildWebPackageVerifier, inspectWebPackage } from "./web_package.mjs";

const root = resolve(import.meta.dirname, "..");
const fixtures = join(root, "fixtures/consumers/web");
const args = process.argv.slice(2);
const typesOnly = args[0] === "--types-only";
const bindingTests = args[0] === "--binding-tests";
if (typesOnly || bindingTests) args.shift();
assert.ok(args.length <= 1, "Usage: verify_web_consumer.mjs [--types-only | --binding-tests] [generated-package]");
const directory = resolve(
  args[0] ?? process.env.POINTER_GESTURES_WEB_PACKAGE ?? ".web-build/package",
);
const verifier = process.env.POINTER_GESTURES_TEST_VERIFIER ?? await buildWebPackageVerifier();
const { provenance, summary } = await inspectWebPackage(directory, {}, { verifier, fileNames: [] });
const userEnvironment = {};
for (const name of ["HOME", "CFFIXED_USER_HOME"]) {
  if (process.env[name] !== undefined) userEnvironment[name] = process.env[name];
}
const work = await mkdtemp(join(tmpdir(), "pointer-web-consumer-"));
try {
  const emptyPath = join(work, "empty-path");
  await mkdir(emptyPath);
  const config = join(work, "npmrc");
  await writeFile(config, "");
  const env = {
    ...userEnvironment,
    PATH: process.env.PATH,
    TMPDIR: work,
    npm_config_userconfig: config,
    npm_config_globalconfig: join(work, "global-npmrc"),
    npm_config_cache: join(work, "cache"),
    npm_config_registry: "http://127.0.0.1:9/",
    npm_config_offline: "true",
  };
  await writeFile(env.npm_config_globalconfig, "");
  const npm = process.env.NPM_BIN ?? "npm";
  const run = (command, args, cwd, environment = env) =>
    execFileSync(command, args, {
      cwd,
      env: environment,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
    });
  const compiler = process.env.TSC_BIN ?? "tsc";
  const compilerVersion = run(compiler, ["--version"], work).trim();
  const version = /^Version (\S+)$/.exec(compilerVersion)?.[1];
  assert.ok(version, "TypeScript compiler did not report its version");
  assert.equal(compilerVersion, provenance.typescript, "Use the TypeScript compiler recorded in package provenance");
  if (bindingTests) {
    const tests = join(root, "bindings/web/tests");
    const suites = (await readdir(tests))
      .filter((name) => name.endsWith(".test.mjs")).sort().map((name) => join(tests, name));
    assert.ok(suites.length > 0, "No Web binding tests found");
    const packageTests = join(root, "distribution/tests/web_package.test.mjs");
    execFileSync(process.execPath, ["--test", packageTests, ...suites], {
      env: {
        ...process.env,
        POINTER_GESTURES_WEB_PACKAGE: directory,
        POINTER_GESTURES_TEST_VERIFIER: verifier,
      },
      stdio: "inherit",
    });
  }
  const { archive, tarball, consumer, installed } = await installWebConsumer(
    work, directory, "standalone-pointer-consumer", (args, cwd) => run(npm, args, cwd),
  );
  await inspectWebPackage(installed, summary, { verifier, fileNames: [] });
  const typeFixture = join(fixtures, "typescript");
  await cp(join(typeFixture, "consumer.mts"), join(consumer, "consumer.mts"));
  await cp(join(typeFixture, "tsconfig.json"), join(consumer, "tsconfig.json"));
  const typeTrace = run(
    compiler,
    ["--project", "tsconfig.json", "--noEmit", "--pretty", "false", "--traceResolution", "--locale", "en"],
    consumer,
  );
  const resolvedTypes = await realpath(join(installed, "index.d.ts"));
  assert.ok(typeTrace.includes(
    `Module name '@naviapps/pointer-gestures' was successfully resolved to '${resolvedTypes}'`,
  ), "TypeScript did not resolve the installed package declaration export");
  const typeScript = {
    version,
    compilerVersion,
    compileExitCode: 0,
    compileOnly: true,
    noEmit: true,
    installedPackage: true,
    packageDeclarationResolved: true,
    resolutionTraceSHA256: hash("sha256", typeTrace),
    expectedMisuseCases: 7,
  };
  console.log("POINTER_TYPESCRIPT_ACCEPTANCE " + JSON.stringify(typeScript));
  let result = { run: false, reason: "compile-only acceptance" };
  // The installed client has no source checkout, compiler path or native-library override.
  const runtime = { ...userEnvironment, PATH: emptyPath, TMPDIR: work };
  if (!typesOnly) {
    await cp(join(fixtures, "node", "consumer.mjs"), join(consumer, "consumer.mjs"));
    result = JSON.parse(run(process.execPath, ["consumer.mjs"], consumer, runtime));
  }
  const declaration = run(
    process.execPath,
    [
      "--conditions=types",
      "--input-type=module",
      "--eval",
      'console.log(import.meta.resolve("@naviapps/pointer-gestures"))',
    ],
    consumer,
    runtime,
  ).trim();
  assert.equal(await realpath(fileURLToPath(declaration)), resolvedTypes);
  console.log(JSON.stringify({
    result: "passed",
    sourceRevision: summary.sourceRevision,
    node: process.version,
    npm: run(npm, ["--version"], consumer).trim(),
    tarballSHA256: hash("sha256", await readFile(tarball)),
    packedFiles: archive.files.map((entry) => entry.path),
    declarationExport: "index.d.ts resolved, byte-checked and compiled from the installed package",
    typeScript,
    consumer: result,
  }));
} finally {
  await rm(work, { recursive: true, force: true });
}
