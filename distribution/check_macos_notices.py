"""Verify retained Cocoa dependency notices against the locked macOS Rust adapters."""

import os
from pathlib import Path

from sdk_tooling.cargo import CargoDependencies


def main():
    roots = ("pointer-gesture-recognition-macos", "pointer-gesture-rendering-macos")
    targets = ("aarch64-apple-darwin", "x86_64-apple-darwin")
    root = Path(__file__).resolve().parents[1]
    CargoDependencies(root, roots, targets, os.environ).registry_notices()
    print("Verified macOS Rust adapter notices against the locked Cargo archives.")


if __name__ == "__main__":
    main()
