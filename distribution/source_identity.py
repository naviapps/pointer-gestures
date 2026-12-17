"""Identify local Git or controller-frozen source without a VCS-specific frontend."""

import re

from sdk_tooling import vm_environment as vm
from sdk_tooling.adapters import git


def source_identity(root, *, allow_captured=True):
    """Read the selected Git checkout or a controller-frozen source snapshot."""
    identity = vm.source_identity(require_fingerprint=False) if allow_captured else None
    if identity is None:
        identity = (git(root, "rev-parse", "--verify", "HEAD").decode("ascii").strip(), None)
    commit, fingerprint = identity
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Invalid source commit identity")
    return commit, fingerprint
