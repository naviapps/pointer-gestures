"""Shared layout for the two independently consumable gesture SDKs."""

import tomllib
from dataclasses import dataclass
from pathlib import Path

from sdk_tooling.nuget import retained_notice_files

_PACKAGE_DEPENDENCIES = {"recognition": (), "rendering": ("recognition",)}
KINDS = tuple(_PACKAGE_DEPENDENCIES)
DOTNET_README = "bindings/dotnet/README.md"


def packaged_files(root):
    return {
        "README.md": root / DOTNET_README,
        "LICENSE": root / "LICENSE",
        **retained_notice_files(root / "ThirdParty", "licenses"),
    }


@dataclass(frozen=True)
class PackageLayout:
    root: Path
    kind: str

    def __post_init__(self):
        if self.kind not in KINDS:
            raise ValueError("Unknown gesture SDK: " + self.kind)

    @property
    def ffi(self):
        return self.root / "crates" / (self.kind + "-ffi")

    def _manifest(self):
        return tomllib.loads((self.ffi / "Cargo.toml").read_text())

    @property
    def package(self):
        return self._manifest()["package"]["name"]

    def native_filename(self, *, windows):
        manifest = self._manifest()
        name = manifest.get("lib", {}).get("name", manifest["package"]["name"].replace("-", "_"))
        return f"{name}.dll" if windows else f"lib{name}.dylib"

    @property
    def managed_id(self):
        return "NaviApps.PointerGestures." + self.kind.title()

    @property
    def dependencies(self):
        return tuple(PackageLayout(self.root, kind) for kind in _PACKAGE_DEPENDENCIES[self.kind])

    @property
    def installed_packages(self):
        return {layout.managed_id: layout for layout in (self, *self.dependencies)}

    @property
    def project(self):
        return self.root / "bindings/dotnet/src" / self.managed_id / (self.managed_id + ".csproj")

    @property
    def tests(self):
        name = self.managed_id + ".Tests"
        return self.root / "bindings/dotnet/tests" / name / (name + ".csproj")

    @property
    def nuget_consumer(self):
        return self.root / "fixtures/consumers/dotnet" / (self.kind.title() + ".cs")
