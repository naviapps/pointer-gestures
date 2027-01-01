# Pointer Gestures

Follow the public contract in [README.md](README.md), [web/README.md](web/README.md) and the doc
comments of [src/lib.rs](src/lib.rs).

The engine in `src/` owns recognition, matching, timing, recovery, geometry and drawing pace. The
adapters in `src/macos`, `src/windows` and `web` own system resources and translate types.
Applications own permissions, commands, settings and storage. Keep the engine free of dependencies.

Preserve exact matching, the patterns and context captured at the press, the order of effects, and
the last trace before hiding. Always give consumed input back, also when stopping or closing, and
report a failure to do so. Coordinates grow downward. Convert them only at the edge of an adapter.
Copy borrowed data that outlives a native callback.

Test common behavior in Rust. Web tests cover types, errors, lifetimes and disposal.

The probes in `examples/` install hooks and post input. Run them only when asked, in an isolated
desktop that you own. Never change permissions, TCC, credentials or user data for a test.

Keep the notices in `legal/` byte for byte.

Use `mise run check`, and `mise run check-web` for the npm package. The first lints the code of every
platform but tests only the current one. Report which platforms you ran.

Use Git revisions during development. Create version tags and releases only when asked. For a
release, update the version in `Cargo.toml`, `web/Cargo.toml`, `web/package.json` and `Cargo.lock`,
commit to `main` and push a matching tag such as `v0.2.0`. The Release workflow publishes it.

Write maintained code, comments and documentation in English.
