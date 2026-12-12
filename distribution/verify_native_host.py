"""Build and exercise the native Windows x64 recognition and rendering SDKs."""

import argparse
import subprocess
from pathlib import Path

from sdk_tooling import c_headers
from sdk_tooling.adapters import support_inputs
from sdk_tooling.windows_delivery import acceptance_source, locked_fetch_args

from .windows_sdk import KINDS, WindowsSDK, prepare_windows

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--desktop-input",
        action="store_true",
        help="Run the Rust input and overlay probes on an owned isolated Windows desktop",
    )
    args = parser.parse_args()
    before = acceptance_source(ROOT, match_actions=True), support_inputs(ROOT)
    notice_index = ROOT / "ThirdParty/registry-notices.json"
    notices = notice_index.read_bytes()
    env, host, tools = prepare_windows()
    subprocess.run(locked_fetch_args(), cwd=ROOT, env=env, check=True)
    c_headers.prepare_generated(ROOT, env=env)
    sdks = [WindowsSDK(ROOT, kind, env=env) for kind in KINDS]
    for sdk in sdks:
        sdk.build(host, tools)
        sdk.test_native(host, tools)
    if args.desktop_input:
        for sdk in sdks:
            sdk.test_desktop(host)
    if notice_index.read_bytes() != notices:
        raise ValueError("Native acceptance changed the retained notice index")
    if (acceptance_source(ROOT, match_actions=True), support_inputs(ROOT)) != before:
        raise ValueError("SDK source or local tooling changed during native acceptance")
    print(f"Both Windows x64 SDKs passed native acceptance on {host}.")


if __name__ == "__main__":
    main()
