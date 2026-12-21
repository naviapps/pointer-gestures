import { test } from "node:test";
import assert from "node:assert/strict";
import { pathToFileURL } from "node:url";
import { readFile } from "node:fs/promises";
import { join } from "node:path";

const directory = process.env.POINTER_GESTURES_TEST_PACKAGE;
assert.ok(directory, "Run the binding tests with mise run check-web-consumer -- --binding-tests");
const wasm = await readFile(join(directory, "pointer_gestures_wasm_bg.wasm"));
const { default: init, initSync, GestureSession } = await import(
  pathToFileURL(join(directory, "index.js"))
);

test("initSync cannot replace an in-progress async initialization", async () => {
  await assert.rejects(init(new Uint8Array()), WebAssembly.CompileError);

  const stream = new TransformStream();
  const writer = stream.writable.getWriter();
  const pending = init(
    new Response(stream.readable, { headers: { "Content-Type": "application/wasm" } }),
  );
  const alsoPending = init(wasm);
  try {
    assert.throws(() => initSync(wasm), /Await init\(\)/);
  } finally {
    await writer.write(wasm);
    await writer.close();
    await Promise.all([pending, alsoPending]);
  }

  const session = new GestureSession();
  try {
    session.register(["right"], 7);
    initSync(wasm);
    session.begin({ x: 0, y: 0 }, 0);
    session.move({ x: 40, y: 0 }, 20);
    assert.equal(session.end({ x: 60, y: 0 }, 40).matchId, 7);
  } finally {
    session.dispose();
  }
});
