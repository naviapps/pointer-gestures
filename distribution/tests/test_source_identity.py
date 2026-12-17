import os
import unittest
from pathlib import Path
from unittest.mock import patch

from distribution.source_identity import source_identity


class SourceIdentityTests(unittest.TestCase):
    def test_frozen_workspace_requires_no_git_metadata(self):
        with (
            patch.dict(
                os.environ,
                {"VM_RUNNER_SOURCE_COMMIT": "a" * 40, "VM_RUNNER_SOURCE_FINGERPRINT": "b" * 64},
                clear=True,
            ),
            patch(
                "distribution.source_identity.git",
                side_effect=AssertionError("Unexpected Git query"),
            ),
        ):
            self.assertEqual(source_identity(Path("source")), ("a" * 40, "b" * 64))

    def test_checkout_without_controller_context_retains_git_identity(self):
        with (
            patch.dict(os.environ, {}, clear=True),
            patch("distribution.source_identity.git", return_value=b"c" * 40 + b"\n") as query,
        ):
            self.assertEqual(source_identity(Path("source")), ("c" * 40, None))
            query.assert_called_once_with(Path("source"), "rev-parse", "--verify", "HEAD")

    def test_explicit_checkout_ignores_a_different_controller_snapshot(self):
        with (
            patch.dict(os.environ, VM_RUNNER_SOURCE_COMMIT="a" * 40),
            patch("distribution.source_identity.git", return_value=b"c" * 40 + b"\n"),
        ):
            self.assertEqual(
                source_identity(Path("source"), allow_captured=False), ("c" * 40, None)
            )

    def test_malformed_context_is_rejected_before_native_work(self):
        for commit, fingerprint in [("invalid", "b" * 64), ("a" * 40, "invalid")]:
            with patch.dict(
                os.environ,
                {"VM_RUNNER_SOURCE_COMMIT": commit, "VM_RUNNER_SOURCE_FINGERPRINT": fingerprint},
                clear=True,
            ):
                with self.assertRaises(ValueError):
                    source_identity(Path("source"))
