"""Check the layout and ownership of both C SDK bindings."""

import argparse
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from sdk_tooling.c_compiler import compile_c
from sdk_tooling.xcframework import xcframeworks

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--windows-layout", action="store_true", help="Cross-check Windows layouts")
    args = parser.parse_args()
    products = xcframeworks(ROOT)
    if args.windows_layout:
        if not (clang := shutil.which("clang")):
            print("Clang unavailable. Run Windows native acceptance to check C layouts.")
            return
        for product in products.values():
            subprocess.run(
                [
                    clang,
                    "--target=x86_64-pc-windows-msvc",
                    "-std=c11",
                    "-ffreestanding",
                    "-fsyntax-only",
                    "-I",
                    product.ffi / "include",
                    product.ffi / "tests/c/layout.c",
                ],
                check=True,
            )
        return

    artifacts = Path(os.environ.get("ARTIFACTS", ROOT / "Artifacts")).resolve()
    compiler = ("xcrun", "clang")
    with tempfile.TemporaryDirectory(prefix="pointer-c-bindings-") as scratch:
        for name, product in products.items():
            include = product.ffi / "include"
            fixtures = product.ffi / "tests/c"
            subprocess.run(
                [
                    *compiler,
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-I",
                    include,
                    "-fsyntax-only",
                    fixtures / "layout.c",
                ],
                check=True,
            )
            framework = artifacts / product.artifact.name / "macos-arm64_x86_64"
            executable = compile_c(
                fixtures / "ownership.c",
                output=Path(scratch) / name,
                compiler=compiler,
                env=os.environ,
                cwd=scratch,
                standard="c11",
                include_dirs=(include,),
                libraries=("-framework", product.module),
                flags=(
                    "-fsanitize=address",
                    "-F",
                    framework,
                    "-Xlinker",
                    "-rpath",
                    "-Xlinker",
                    framework,
                ),
            )
            subprocess.run([executable], cwd=scratch, check=True)


if __name__ == "__main__":
    main()
