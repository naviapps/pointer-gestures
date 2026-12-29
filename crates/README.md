# Pointer Gestures for Rust

Use [`pointer-gesture-recognition`](https://github.com/naviapps/pointer-gestures#host-driven-recognition)
to match pointer events from your event loop against registered patterns.
Use [`pointer-gesture-rendering`](https://github.com/naviapps/pointer-gestures#portable-rendering)
to draw previews and live traces. Enable its `raster` feature for CPU images.
Either crate works without a desktop adapter.

For native input capture or overlays, choose the adapter for your platform.
Your application owns permission prompts and command execution.

- On macOS, use [`pointer-gesture-recognition-macos`](https://github.com/naviapps/pointer-gestures#native-macos-recognizer)
  or [`pointer-gesture-rendering-macos`](https://github.com/naviapps/pointer-gestures#native-macos-overlay)
  on the AppKit main thread. Both use `pointer-gesture-macos-run-loop` for scheduling.
- On Windows, see the [Windows integration guide](https://github.com/naviapps/pointer-gestures/blob/main/docs/WINDOWS.md)
  for `pointer-gesture-recognition-windows` and `pointer-gesture-rendering-windows`.

Follow the [installation guide](https://github.com/naviapps/pointer-gestures#rust-installation)
to run a standalone example. When installing from Git, pin all Pointer Gestures
dependencies to the same published commit.
