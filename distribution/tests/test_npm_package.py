"""Check that the Web package fingerprints staged non-Rust source files."""

import shutil
import tempfile
import unittest
from pathlib import Path

from distribution import npm_package


class WebPackageInputsTests(unittest.TestCase):
    def test_staged_data_file_changes_the_source_inventory(self):
        checkout = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "source"
            for name in npm_package.inputs(checkout):
                if name.startswith("@sdk-tooling/"):
                    continue
                target = source / name
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(checkout / name, target)
            workspace = root / "workspace"
            name = "crates/rendering/src/data/fixture.txt"
            asset = source / name
            asset.parent.mkdir()
            asset.write_bytes(b"first snapshot")
            before = npm_package.inputs(source)
            npm_package.stage_workspace(source, workspace)
            staged = workspace / "portable/rendering/src/data/fixture.txt"
            self.assertEqual(staged.read_bytes(), asset.read_bytes())
            asset.write_bytes(b"second snapshot")
            after = npm_package.inputs(source)
            self.assertEqual({key for key in before if before[key] != after[key]}, {name})
