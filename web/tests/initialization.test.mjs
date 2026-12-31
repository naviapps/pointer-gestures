import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import init, { initSync, GestureSession } from "../dist/index.js";

const wasm = await readFile(new URL("../dist/pointer_gestures_wasm_bg.wasm", import.meta.url));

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
