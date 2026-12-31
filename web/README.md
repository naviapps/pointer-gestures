# Pointer Gestures for the Web

Recognize mouse and touch gestures such as "right, then down" in the browser, and draw their traces.
It is the engine of the [Rust crate](https://github.com/naviapps/pointer-gestures) in WebAssembly,
with TypeScript types and no dependencies.

## Usage

```sh
npm install @naviapps/pointer-gestures
```

```javascript
import init, { GestureSession, tracePath } from "@naviapps/pointer-gestures";

await init();

const session = new GestureSession();
session.register(["right", "down"], 42);

session.begin({ x: 0, y: 0 }, 0);
session.move({ x: 80, y: 0 }, 20);
session.move({ x: 80, y: 60 }, 40);
const { matchId, trace } = session.end({ x: 80, y: 60 }, 60);

console.log(matchId); // 42
console.log(tracePath(trace)); // commands for a canvas or SVG path
session.dispose();
```

In a page, pass the position and `timeStamp` of each pointer event, and call `cancel` on
`pointercancel`. When an update has a `deadlineMs`, call `tick` at that time. Capture the pointer and
prevent default actions yourself.

Zero is a valid identifier, so compare `matchId` with `null`.

| Call                          | Purpose                                                         |
| ----------------------------- | --------------------------------------------------------------- |
| `register`, `remove`, `clear` | Change the patterns for the next stroke                         |
| `setRecording`                | Record any stroke, then read `lastSession.directions`           |
| `setOptions`                  | Change distances and time limits                                |
| `validatePattern`             | Check a pattern before registering it                           |
| `tracePath`                   | Make the path of a live trace                                   |
| `patternPath`                 | Make a preview of a pattern, with a `stroke` and an `arrowhead` |

## Loading the WebAssembly file

`init()` fetches the file next to the module. If your bundler moves it, pass its URL:

```javascript
import wasmUrl from "@naviapps/pointer-gestures/pointer_gestures_wasm_bg.wasm?url";

await init(wasmUrl);
```

In Node.js, pass the bytes to `initSync`:

```javascript
import { readFile } from "node:fs/promises";
import { initSync } from "@naviapps/pointer-gestures";

const file = import.meta.resolve("@naviapps/pointer-gestures/pointer_gestures_wasm_bg.wasm");
initSync(await readFile(new URL(file)));
```

A Content Security Policy needs `'wasm-unsafe-eval'` in `script-src`. For TypeScript, include `"DOM"`
in `lib`.

## License

[MIT](https://github.com/naviapps/pointer-gestures/blob/main/LICENSE). `THIRD_PARTY_NOTICES` holds the
licenses of the included Rust code.
