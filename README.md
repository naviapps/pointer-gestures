# Pointer Gestures

Recognize mouse gestures such as "right, then down", capture them in every app on macOS and Windows,
and draw their traces.

- **Exact patterns.** A gesture is a list of directions. It matches in full or not at all, so there
  is no score to tune.
- **No lost clicks.** Input that turns out not to be a gesture is given back to the app under the
  pointer.
- **Use what you need.** The recognition engine has no dependencies and no clock. System-wide input
  and the overlay are optional features.

The same engine runs in the browser as
[`@naviapps/pointer-gestures`](https://github.com/naviapps/pointer-gestures/tree/main/web).

## Usage

```sh
cargo add pointer-gestures
```

Register patterns, then pass the engine your pointer events with a time in nanoseconds:

```rust
use pointer_gestures::{Direction, Effect, Engine, Event, Options, Point};

let mut engine = Engine::new(Options::default())?;
engine.matcher_mut().register(&[Direction::Right, Direction::Down], 42)?;

let button = 1;
engine.step(Event::Start, 0);
engine.step(Event::Down { button, point: Point { x: 0., y: 0. } }, 0);
engine.step(Event::Move { button, point: Point { x: 80., y: 0. } }, 20_000_000);
engine.step(Event::Move { button, point: Point { x: 80., y: 60. } }, 40_000_000);
let output = engine.step(Event::Up { button, point: Point { x: 80., y: 60. } }, 60_000_000);

assert!(output.effects.contains(&Effect::Match(42)));
# Ok::<(), Box<dyn std::error::Error>>(())
```

Carry out the effects in order. They also tell you when to give a click back. Y grows downward, and
distances use the unit of your points. `Options` sets the distances and time limits.

## Features

| Feature   | Adds                                                               | Platforms      |
| --------- | ------------------------------------------------------------------ | -------------- |
| (none)    | `Engine`, `Matcher`, and the paths of traces and previews          | All            |
| `raster`  | `drawing::raster`, which draws a path into an image                | All            |
| `input`   | `macos::Recognizer` and `windows::Recognizer` for input in any app | macOS, Windows |
| `overlay` | `macos::Overlay` and `windows::Overlay`, a click-through trace     | macOS, Windows |

### macOS

`macos::Recognizer` runs on the main thread and calls your `RecognizerHost`. It needs the
Accessibility permission, which your application requests. Starting fails without it and is tried
again on the schedule you pass.

### Windows

`windows::Recognizer` runs its input hooks on a thread of its own. Read its results with `try_read`
when the notification handle is signaled:

```rust,ignore
use pointer_gestures::windows::{ReadResult, Recognizer};
use pointer_gestures::{Matcher, Options};

let mut recognizer = Recognizer::start(Options::default(), &Matcher::default())?;
while let ReadResult::Frame(frame) = recognizer.try_read()? {
    println!("{frame:?}");
}
recognizer.stop()?;
```

Windows does not let a process capture input meant for an app with higher privileges. Call `stop`
before you exit to see whether held input was given back.

## Development

Before opening a pull request, run `mise run check` with [mise](https://mise.jdx.dev/) and rustup. Run
`mise run check-web` after a change to `web/` or the engine. The tests never touch your desktop.

The probes in `examples/` do: they install input hooks and post clicks. Run them only on a desktop
nobody is using, such as a virtual machine.

For a release, update the version in `Cargo.toml`, `web/Cargo.toml`, `web/package.json` and
`Cargo.lock`. Commit to `main` and push a matching tag such as `v0.2.0`. The Release workflow runs the
checks, publishes to crates.io and npm with Trusted Publishing and creates the GitHub release. Run it
manually to check authentication only.

## License

[MIT](https://github.com/naviapps/pointer-gestures/blob/main/LICENSE)
