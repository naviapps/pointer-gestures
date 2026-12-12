"""Check the .NET staging boundary without invoking the managed toolchain."""

import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from distribution.verify_dotnet import stage_frameworks


class FrameworkStagingTests(unittest.TestCase):
    def test_stages_only_bytes_named_in_the_verified_receipt(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            product = SimpleNamespace(
                module="Fixture",
                library="fixture_ffi",
                artifact=root / "Fixture.xcframework",
                receipt=root / "Fixture.build.json",
            )
            binary = product.artifact / "macos-arm64_x86_64/Fixture.framework/Fixture"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"verified bytes")
            product.receipt.write_text(
                json.dumps(
                    {
                        "outputs": {
                            binary.relative_to(root).as_posix(): hashlib.sha256(
                                b"verified bytes"
                            ).hexdigest()
                        }
                    }
                )
            )
            destination = root / "interop"
            staged = destination / "libfixture_ffi.dylib"
            with patch(
                "distribution.verify_dotnet.xcframeworks", return_value={"recognition": product}
            ):
                stage_frameworks(root, destination)
                self.assertEqual(staged.read_bytes(), b"verified bytes")
                binary.write_bytes(b"replacement bytes")
                with self.assertRaisesRegex(ValueError, "changed the accepted artifact bytes"):
                    stage_frameworks(root, destination)
                self.assertEqual(staged.read_bytes(), b"verified bytes")
