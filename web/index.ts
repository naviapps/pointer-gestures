import initWasm, {
  initSync as initializeSync,
  RawSession,
  rawLiveTrace,
  rawPattern,
  rawValidatePattern,
  type RawPattern,
  type RawSessionReport,
  type RawTrace,
  type RawUpdate,
} from "./pointer_gestures_wasm.js";

/** One of the four directions a stroke can run in. */
export type Direction = "up" | "down" | "left" | "right";

/** A position in any unit. Y grows downward. */
export interface Point {
  x: number;
  y: number;
}

/** One drawing command, in the shape of the matching canvas or SVG command. */
export type PathCommand =
  | { type: "move" | "line"; to: Point }
  | { type: "cubic"; control1: Point; control2: Point; to: Point }
  | { type: "close" };

/** The stroke so far. It is frozen and stays valid when the session changes. */
export interface GestureTrace {
  readonly directions: readonly Direction[];
  /** The start, followed by the end of each direction. */
  readonly points: readonly Readonly<Point>[];
  /** The latest pointer position. */
  readonly tail: Readonly<Point> | null;
}

/** How a press ended. */
export type SessionOutcome =
  | "matched"
  | "recorded"
  /** A click or a short movement. */
  | "below-threshold"
  /** Only the beginning of a pattern. */
  | "unmatched"
  /** No pattern starts with these directions. */
  | "unmatched-prefix"
  | "cancelled"
  | "stopped"
  /** Pressed again without a release. */
  | "superseded"
  | "time-limit"
  | "idle-limit"
  /** Released without a usable position. */
  | "invalid-release"
  | "direction-limit";

/** A summary of a finished stroke or click, without coordinates. */
export interface SessionReport {
  /** Identifies the press within its session. */
  generation: bigint;
  outcome: SessionOutcome;
  /** Time since the press. */
  elapsedMs: number;
  /** Time since the pointer last moved. */
  idleMs: number;
  /** How many positions were received. */
  pointCount: bigint;
  /** The farthest the pointer got from the press, horizontally or vertically. */
  maxDistance: number;
  /** Whether a stroke started. */
  captured: boolean;
  recording: boolean;
  directions: Direction[];
  /** The direction that ended the stroke. */
  rejectedDirection: Direction | null;
}

/** The state after one call. */
export interface GestureUpdate {
  /** The identifier of the matched pattern. Zero is a valid identifier. */
  matchId: number | null;
  /** The stroke to draw, including its last position when it ends. */
  trace: GestureTrace | null;
  /** Whether the pointer is still held. */
  active: boolean;
  /** When to call `tick` next. */
  deadlineMs: number | null;
  /** Whether a trace you have not drawn yet is outdated and should be dropped. */
  discardPendingTrace: boolean;
  /** Whether a time limit ended the stroke. */
  expired: boolean;
  /** The latest finished stroke or click. A new `generation` marks a new one. */
  lastSession: SessionReport | null;
}

/** How movement becomes directions. Distances use the unit of your points. */
export interface GestureOptions {
  /** How far the pointer moves before a stroke starts. Defaults to 10. */
  startDistance?: number;
  /** How far the pointer moves before a new direction counts. Defaults to 25. */
  turnDistance?: number;
  /** The most recorded positions. Defaults to 256. */
  maxPoints?: number;
  /** The most directions in a stroke, up to 4096. Defaults to 64. */
  maxDirections?: number;
  /** Ends a stroke this long after the press. Defaults to 1000, and `null` turns it off. */
  timeLimitMs?: number | null;
  /** Ends a stroke when the pointer rests this long. Defaults to `null`, which is off. */
  idleLimitMs?: number | null;
}

export interface SessionOptions extends GestureOptions {
  /** Records any stroke instead of matching the registered patterns. */
  recording?: boolean;
}

/** The canvas and stroke of a pattern preview. */
export interface PatternOptions {
  width: number;
  height: number;
  /** Space kept free along each edge. Defaults to 8. */
  padding?: number;
  /** Defaults to 3. */
  lineWidth?: number;
  /** Whether to return an arrowhead. Defaults to true. */
  arrowhead?: boolean;
  /** Multiplies the corner radius. Defaults to 1, and zero keeps turns sharp. */
  radiusScale?: number;
}

let initialized = false;
let pendingAsyncInitializations = 0;

/** Loads the WebAssembly file next to this module, or the given one. Await it before anything else. */
export default async function init(
  input?: RequestInfo | URL | Response | BufferSource | WebAssembly.Module,
): Promise<void> {
  if (initialized) return;
  pendingAsyncInitializations++;
  try {
    await initWasm(input === undefined ? undefined : { module_or_path: input });
    initialized = true;
  } finally {
    pendingAsyncInitializations--;
  }
}

/** Like `init`, but from bytes or a module you already have. */
export function initSync(module: BufferSource | WebAssembly.Module): void {
  if (initialized) return;
  // A pending loader could replace the instance and invalidate existing session handles.
  if (pendingAsyncInitializations > 0)
    throw new Error("Await init() to finish before calling initSync()");
  initializeSync({ module });
  initialized = true;
}

const directionNames: readonly (Direction | undefined)[] = [undefined, "up", "down", "left", "right"];
const outcomes: readonly (SessionOutcome | undefined)[] = [
  undefined,
  "matched",
  "recorded",
  "below-threshold",
  "unmatched",
  "unmatched-prefix",
  "cancelled",
  "stopped",
  "superseded",
  "time-limit",
  "idle-limit",
  "invalid-release",
  "direction-limit",
];

function decodeDirections(values: Uint8Array): Direction[] {
  return Array.from(values, (code) => directionNames[code]!);
}

function decodeSession(report: RawSessionReport | undefined): SessionReport | null {
  if (!report) return null;
  try {
    return {
      generation: report.generation,
      outcome: outcomes[report.outcome]!,
      elapsedMs: report.elapsedMs,
      idleMs: report.idleMs,
      pointCount: report.pointCount,
      maxDistance: report.maxDistance,
      captured: report.captured,
      recording: report.recording,
      directions: decodeDirections(report.directions()),
      rejectedDirection: directionNames[report.rejectedDirection ?? 0] ?? null,
    };
  } finally {
    report.free();
  }
}
type PatternRejection = "empty" | "too-long" | "repeated-direction" | "invalid-direction";

/** Why a pattern cannot be registered. `index` is the position of the rejected direction. */
export class GesturePatternError extends RangeError {
  readonly reason: PatternRejection;
  readonly index: number | null;

  constructor(reason: PatternRejection, index: number | null) {
    super(
      `Invalid gesture pattern: ${reason}${index === null ? "" : ` at index ${index}`}`,
    );
    this.name = "GesturePatternError";
    this.reason = reason;
    this.index = index;
  }
}

/** Checks a pattern and returns the error, or null when it can be registered. */
export function validatePattern(pattern: readonly Direction[]): GesturePatternError | null {
  return patternError(rawValidatePattern(directionCodes(pattern, false)));
}

const patternRejections: readonly (PatternRejection | undefined)[] = [
  undefined,
  "empty",
  "too-long",
  "repeated-direction",
  "invalid-direction",
];

function patternError([code, index]: Uint32Array): GesturePatternError | null {
  return code === 0
    ? null
    : new GesturePatternError(patternRejections[code]!, index === 0xffffffff ? null : index);
}

function directionCodes(pattern: readonly Direction[], strict = true): Uint32Array {
  return Uint32Array.from(pattern, (direction) => {
    const code = directionNames.indexOf(direction);
    if (code < 1 && strict) throw new TypeError("Unknown gesture direction");
    return Math.max(0, code);
  });
}

function decodeCommands(values: Float64Array): PathCommand[] {
  const result: PathCommand[] = [];
  let cursor = 0;
  const point = () => ({ x: values[cursor++], y: values[cursor++] });
  while (cursor < values.length) {
    const kind = values[cursor++];
    switch (kind) {
      case 1:
        result.push({ type: "move", to: point() });
        break;
      case 2:
        result.push({ type: "line", to: point() });
        break;
      case 3:
        result.push({
          type: "cubic",
          control1: point(),
          control2: point(),
          to: point(),
        });
        break;
      case 4:
        result.push({ type: "close" });
        break;
      default:
        throw new Error("Unsupported gesture path command");
    }
  }
  return result;
}

function decodeUpdate(update: RawUpdate): GestureUpdate {
  try {
    return {
      matchId: update.matched ?? null,
      trace: decodeTrace(update.takeTrace()),
      active: update.active,
      deadlineMs: update.deadlineMs ?? null,
      discardPendingTrace: update.discardPendingTrace,
      expired: update.expired,
      lastSession: decodeSession(update.takeLastSession()),
    };
  } finally {
    update.free();
  }
}

function decodeTrace(trace: RawTrace | undefined): GestureTrace | null {
  if (!trace) return null;
  try {
    const directions = decodeDirections(trace.directions());
    const coordinates = trace.coordinates();
    const tailOffset = (directions.length + 1) * 2;
    const points = [];
    for (let i = 0; i < tailOffset; i += 2)
      points.push(Object.freeze({ x: coordinates[i], y: coordinates[i + 1] }));
    return Object.freeze({
      directions: Object.freeze(directions),
      points: Object.freeze(points),
      tail: coordinates.length > tailOffset
        ? Object.freeze({ x: coordinates[tailOffset], y: coordinates[tailOffset + 1] })
        : null,
    });
  } finally {
    trace.free();
  }
}

function isUint32(value: number): boolean {
  return Number.isInteger(value) && value >= 0 && value <= 0xffffffff;
}

type RawOptions = [
  startDistance: number | undefined,
  turnDistance: number | undefined,
  maxPoints: number | undefined,
  maxDirections: number | undefined,
  timeLimitMs: number | undefined,
  idleLimitMs: number | undefined,
];

function rawOptions(options: GestureOptions): RawOptions {
  const { startDistance, turnDistance, maxPoints, maxDirections, timeLimitMs, idleLimitMs } = options;
  for (const [name, value] of Object.entries({ maxPoints, maxDirections }))
    if (value !== undefined && !isUint32(value))
      throw new RangeError(`${name} must be an integer from 0 through 4294967295`);
  for (const [name, value] of Object.entries({ startDistance, turnDistance }))
    if (value === null) throw new TypeError(`${name} must be a number`);
  const limit = (value: number | null | undefined) => value === null ? Infinity : value;
  return [
    startDistance,
    turnDistance,
    maxPoints,
    maxDirections,
    limit(timeLimitMs),
    limit(idleLimitMs),
  ];
}

// Rust reports invalid values as strings. Anything else is a WebAssembly failure.
function throwNative(error: unknown): never {
  throw typeof error === "string" ? new RangeError(error) : error;
}

// Keeps the WebAssembly objects out of the public type.
const sessionHandles = new WeakMap<GestureSession, RawSession>();

function sessionHandle(session: GestureSession): RawSession {
  const raw = sessionHandles.get(session);
  if (!raw) throw new Error("GestureSession has been disposed");
  return raw;
}

function step(
  session: GestureSession,
  method: "begin" | "moved" | "end",
  point: Point,
  nowMs: number,
): GestureUpdate;
function step(
  session: GestureSession,
  method: "cancel" | "tick",
  point: null,
  nowMs: number,
): GestureUpdate;
function step(
  session: GestureSession,
  method: "begin" | "moved" | "end" | "cancel" | "tick",
  point: Point | null,
  nowMs: number,
): GestureUpdate {
  const raw = sessionHandle(session);
  try {
    return decodeUpdate(
      method === "cancel" || method === "tick"
        ? raw[method](nowMs)
        : raw[method](point!.x, point!.y, nowMs),
    );
  } catch (error) {
    throwNative(error);
  }
}

/**
 * Turns the pointer events of one element into gestures.
 *
 * You pass the events and their times, which come from one clock such as
 * `event.timeStamp`, and call `tick` at `deadlineMs`. Call `dispose` when done.
 */
export class GestureSession {
  constructor({ recording = false, ...options }: SessionOptions = {}) {
    if (typeof recording !== "boolean")
      throw new TypeError("recording must be a boolean");
    try {
      sessionHandles.set(this, new RawSession(...rawOptions(options), recording));
    } catch (error) {
      throwNative(error);
    }
  }

  /**
   * Registers a pattern under an identifier from 0 through 4294967295, replacing an
   * earlier one. Throws a `GesturePatternError` if a stroke cannot produce it.
   */
  register(pattern: readonly Direction[], identifier: number): void {
    if (!isUint32(identifier))
      throw new RangeError("identifier must be an integer from 0 through 4294967295");
    const error = patternError(
      sessionHandle(this).register(directionCodes(pattern, false), identifier),
    );
    if (error) throw error;
  }

  /** Removes a pattern and returns its identifier. A stroke in progress keeps it. */
  remove(pattern: readonly Direction[]): number | null {
    return sessionHandle(this).remove(directionCodes(pattern)) ?? null;
  }

  /** Removes every pattern. A stroke in progress keeps them. */
  clear(): void {
    sessionHandle(this).clear();
  }

  /** Sets whether the next strokes are recorded instead of matched. */
  setRecording(enabled: boolean, nowMs: number): GestureUpdate {
    if (typeof enabled !== "boolean")
      throw new TypeError("recording must be a boolean");
    try {
      return decodeUpdate(sessionHandle(this).setRecording(enabled, nowMs));
    } catch (error) {
      throwNative(error);
    }
  }

  /**
   * Replaces all options, using the defaults for missing ones. The limits of a stroke
   * in progress restart when something changed, or always with `restartLimits`.
   */
  setOptions(
    options: GestureOptions,
    nowMs: number,
    { restartLimits = false }: { restartLimits?: boolean } = {},
  ): GestureUpdate {
    if (typeof restartLimits !== "boolean")
      throw new TypeError("restartLimits must be a boolean");
    const session = sessionHandle(this);
    try {
      return decodeUpdate(session.setOptions(...rawOptions(options), nowMs, restartLimits));
    } catch (error) {
      throwNative(error);
    }
  }

  /** Starts a stroke at a pointer press. */
  begin(point: Point, nowMs: number): GestureUpdate {
    return step(this, "begin", point, nowMs);
  }
  /** Continues the stroke. */
  move(point: Point, nowMs: number): GestureUpdate {
    return step(this, "moved", point, nowMs);
  }
  /** Ends the stroke at the pointer release. A position that is not finite never matches. */
  end(point: Point, nowMs: number): GestureUpdate {
    return step(this, "end", point, nowMs);
  }
  /** Drops the stroke, for example on `pointercancel`. */
  cancel(nowMs: number): GestureUpdate {
    return step(this, "cancel", null, nowMs);
  }
  /** Checks the time limits. */
  tick(nowMs: number): GestureUpdate {
    return step(this, "tick", null, nowMs);
  }

  /** Frees the WebAssembly memory. The session cannot be used afterwards. */
  dispose(): void {
    const raw = sessionHandles.get(this);
    if (!raw) return;
    sessionHandles.delete(this);
    raw.free();
  }
}

/** Makes the path of a live trace, with straight directions and rounded turns. */
export function tracePath(
  trace: GestureTrace | null,
  { radiusScale = 1 }: { radiusScale?: number } = {},
): PathCommand[] {
  if (trace === null) return [];
  const { points, tail } = trace;
  const tailOffset = points.length * 2;
  const coordinates = new Float64Array(tailOffset + (tail === null ? 0 : 2));
  for (let i = 0; i < points.length; i++) {
    coordinates[i * 2] = points[i].x;
    coordinates[i * 2 + 1] = points[i].y;
  }
  if (tail !== null) {
    coordinates[tailOffset] = tail.x;
    coordinates[tailOffset + 1] = tail.y;
  }
  try {
    return decodeCommands(
      rawLiveTrace(
        directionCodes(trace.directions),
        coordinates,
        tail !== null,
        radiusScale,
      ),
    );
  } catch (error) {
    throwNative(error);
  }
}

/** Makes the path of a pattern preview: `stroke` to outline and `arrowhead` to fill. */
export function patternPath(
  directions: readonly Direction[],
  { width, height, padding, lineWidth, arrowhead, radiusScale }: PatternOptions,
): { stroke: PathCommand[]; arrowhead: PathCommand[] } {
  let path: RawPattern;
  try {
    path = rawPattern(
      directionCodes(directions),
      width,
      height,
      padding,
      lineWidth,
      arrowhead,
      radiusScale,
    );
  } catch (error) {
    throwNative(error);
  }
  try {
    return {
      stroke: decodeCommands(path.takeStroke()),
      arrowhead: decodeCommands(path.takeArrowhead()),
    };
  } finally {
    path.free();
  }
}
