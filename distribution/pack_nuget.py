"""Build the paired Recognition and Rendering NuGet packages for distribution."""

from pathlib import Path

from sdk_tooling import c_headers, nuget
from sdk_tooling.xcframework import xcframeworks

from distribution.nuget import MACOS_RIDS
from distribution.package_layout import KINDS, packaged_files
from distribution.windows_sdk import RID, WindowsSDK

ROOT = Path(__file__).resolve().parents[1]
RUNTIMES = (*MACOS_RIDS, RID)


def pack(runtimes, *, root=ROOT):
    """Build the paired Recognition and Rendering NuGet packages for distribution."""
    c_headers.prepare_generated(root)
    package_files = packaged_files(root)
    products = xcframeworks(root)

    packages = {}
    for kind in KINDS:
        sdk = WindowsSDK(root, kind)
        packages[kind] = nuget.pack_native(
            products[kind],
            project=sdk.csproj,
            package_files=package_files,
            nuget_config=root / "bindings/dotnet/NuGet.Config",
            runtimes=runtimes,
            sources=[packages[dependency.kind].parent for dependency in sdk.layout.dependencies],
            input_files=[
                root / "sdk-tooling.toml",
                root / "mise.toml",
                root / "distribution/package_layout.py",
                root / "distribution/pack_nuget.py",
            ],
            windows_output_root=sdk.native,
            windows_source_inputs=sdk.sources,
        )
    return packages["rendering"], packages["recognition"]


def main():
    nuget.pack_native_cli(pack, runtimes=RUNTIMES, require_all=True, multiple=True)


if __name__ == "__main__":
    main()
