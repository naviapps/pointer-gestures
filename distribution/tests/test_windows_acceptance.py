"""Exercise Pointer Gestures' Windows Rust acceptance and retained evidence."""

import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import call, patch

from sdk_tooling import windows, windows_rust_acceptance
from sdk_tooling.artifacts import file_sha256

from distribution import verify_native_host as host


class WindowsAcceptanceTests(unittest.TestCase):
    commit = "a" * 40
    fingerprint = "b" * 64

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.source = self.root / "crates/recognition/src/lib.rs"
        self.source.parent.mkdir(parents=True)
        self.source.write_text("pub fn recognition() {}\n", encoding="utf-8")
        for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
            (self.root / name).write_text(name, encoding="utf-8")
        self.enterContext(patch.object(windows, "host_architecture", return_value="arm64"))
        self.msvc = self.enterContext(
            patch.object(
                windows,
                "native_msvc_environment",
                side_effect=lambda _, env, **kw: (dict(env), None),
            )
        )
        self.machine = self.enterContext(patch.object(windows, "require_pe_machine"))
        runner = self.enterContext(patch.object(windows_rust_acceptance, "subprocess"))
        self.runner = runner.run
        self.runner.side_effect = self.run_command
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def committed_checkout(self):
        environment = {
            key: value
            for key, value in os.environ.items()
            if not key.upper().startswith(("GIT_", "VM_RUNNER_"))
        }
        environment.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")

        def git(*arguments):
            return subprocess.check_output(
                ("git", "-c", f"core.hooksPath={os.devnull}", *arguments),
                cwd=self.root,
                env=environment,
                text=True,
            ).strip()

        git("init", "--quiet")
        git("add", "--all")
        git(
            "-c",
            "user.name=SDK Acceptance",
            "-c",
            "user.email=fixture@example.com",
            "commit",
            "--quiet",
            "-m",
            "Add SDK acceptance fixture",
        )
        return git("rev-parse", "HEAD"), environment

    def run_command(self, command, *, cwd, env, check):
        if "--evidence" in command:
            report = Path(command[command.index("--evidence") + 1])
            report.parent.mkdir()
            report.write_text('{"state": "passed"}\n', encoding="utf-8")
            report.with_suffix(".Cargo.lock").write_text("consumer lockfile\n", encoding="utf-8")
        elif command[:2] == ("cargo", "build"):
            target = command[command.index("--target-dir") + 1]
            name = command[command.index("--example") + 1]
            directory = target / host.TARGET / "release/examples"
            directory.mkdir(parents=True, exist_ok=True)
            (directory / (name + ".exe")).write_bytes(name.encode())

    def test_hosted_gate_runs_locked_workspace_and_independent_x64_consumer(self):
        revision, environment = self.committed_checkout()
        runner_temp = self.root / "runner"
        (runner_temp / "sdk-acceptance").mkdir(parents=True)
        environment.update(
            {
                "GITHUB_ACTIONS": "true",
                "GITHUB_SHA": revision,
                "GITHUB_RUN_ID": "12",
                "GITHUB_RUN_ATTEMPT": "2",
                "RUNNER_TEMP": str(runner_temp),
                "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER": "custom-runner",
            }
        )
        receipt = host.accept(self.root, environment)
        self.msvc.assert_called_once_with("arm64", environment, target_architecture="x64")
        calls = self.runner.call_args_list
        self.assertEqual(len(calls), 4)
        workspace = ("--workspace", "--target", host.TARGET, "--locked", "--offline")
        self.assertEqual(calls[0].args[0], ("cargo", "fetch", "--locked", "--target", host.TARGET))
        self.assertEqual(
            calls[1].args[0],
            ("cargo", "clippy", *workspace, "--all-targets", "--", "-D", "warnings"),
        )
        self.assertEqual(calls[2].args[0], ("cargo", "test", *workspace))
        command = calls[3].args[0]
        self.assertEqual(
            command[-9:-1],
            (
                "rust-c-consumers",
                "--language",
                "rust",
                "--windows-architecture",
                "x64",
                "--revision",
                revision,
                "--evidence",
            ),
        )
        consumer_report = Path(command[-1])
        self.assertFalse(consumer_report.is_relative_to(self.root))
        self.assertFalse(consumer_report.exists())
        for invoked in calls:
            env = invoked.kwargs["env"]
            self.assertNotIn("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER", env)
            self.assertEqual(env["RUSTUP_AUTO_INSTALL"], "0")
        self.machine.assert_not_called()
        self.assertEqual(receipt.parent.parent, runner_temp / "sdk-acceptance")
        evidence = json.loads(receipt.read_bytes())
        self.assertEqual(evidence["source"], revision)
        self.assertIsNone(evidence["workspaceFingerprint"])
        self.assertEqual(evidence["target"], host.TARGET)
        self.assertEqual(evidence["hostArchitecture"], "arm64")
        self.assertEqual(evidence["run"], "12")
        self.assertEqual(evidence["attempt"], "2")
        self.assertEqual(evidence["desktopProbes"], [])
        self.assertEqual(
            evidence["rustConsumer"],
            {
                name: file_sha256(receipt.parent / name)
                for name in ("rust-consumer.json", "rust-consumer.Cargo.lock")
            },
        )

    def test_owned_captured_source_runs_both_x64_probes(self):
        directory = self.root / "vm-evidence"
        environment = {
            "VM_RUNNER_SOURCE_COMMIT": self.commit,
            "VM_RUNNER_SOURCE_FINGERPRINT": self.fingerprint,
            "VM_RUNNER_ARTIFACTS_DIR": str(directory),
        }
        receipt = host.accept(self.root, environment, desktop_input=True, workspace_only=True)
        self.assertEqual(receipt.parent.parent, directory)
        evidence = json.loads(receipt.read_bytes())
        self.assertEqual(evidence["workspaceFingerprint"], self.fingerprint)
        self.assertIsNone(evidence["rustConsumer"])
        probes = ["desktop_probe", "desktop_overlay_probe"]
        self.assertEqual(evidence["desktopProbes"], probes)
        self.assertEqual(set(evidence["desktopExecutables"]), {probe + ".exe" for probe in probes})
        commands = [invoked.args[0] for invoked in self.runner.call_args_list]
        self.assertEqual(len(commands), 7)
        self.assertEqual(
            [command[3:7] for command in commands[3:5]],
            [
                ("--package", "pointer-gesture-recognition-windows", "--example", probes[0]),
                ("--package", "pointer-gesture-rendering-windows", "--example", probes[1]),
            ],
        )
        self.assertEqual([command[0].stem for command in commands[-2:]], probes)
        self.assertEqual(commands[-2][1:], ())
        self.assertEqual(commands[-1][1:], ("--owned-desktop",))
        self.assertEqual(
            self.machine.call_args_list, [call(command[0], "x64") for command in commands[-2:]]
        )

    def test_hosted_gate_rejects_desktop_and_workspace_only_options(self):
        for options, message in (
            ({"desktop_input": True}, "owned isolated Windows desktop"),
            ({"workspace_only": True}, "captured source"),
        ):
            with self.subTest(options=options), self.assertRaisesRegex(ValueError, message):
                host.accept(self.root, {"GITHUB_ACTIONS": "true"}, **options)
        self.runner.assert_not_called()

    def test_capture_without_fingerprint_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "valid workspace SHA-256"):
            host.accept(self.root, {"VM_RUNNER_SOURCE_COMMIT": self.commit}, workspace_only=True)
        self.runner.assert_not_called()

    def test_changed_workspace_does_not_publish_acceptance(self):
        def mutate(command, **kwargs):
            self.run_command(command, **kwargs)
            if command[:2] == ("cargo", "test"):
                self.source.write_text("pub fn changed() {}\n", encoding="utf-8")

        self.runner.side_effect = mutate
        environment = {
            "VM_RUNNER_SOURCE_COMMIT": self.commit,
            "VM_RUNNER_SOURCE_FINGERPRINT": self.fingerprint,
        }
        with self.assertRaisesRegex(ValueError, "sources or tools changed"):
            host.accept(self.root, environment, workspace_only=True)
        self.assertFalse((self.root / ".native-build").exists())
