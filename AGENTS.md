# SDK development

This repository owns independent recognition and rendering libraries, their native
adapters, artifact policy and acceptance fixtures. SDK Tooling owns shared build
and verification mechanisms. Hosts own permissions onboarding, application commands
and persistence. The optional macOS and Windows rendering adapters own overlay
resources; hosts explicitly activate them and supply appearance policy.
Read README.md and the affected integration guide before API changes.

Use Git on main. Keep unfinished edits in the working tree; publish coherent,
verified main units only. Preserve consumer pins. Rewrite history only for an
authorized publication. Use GitHub-hosted CI without private dependency credentials.

Use Git commit revisions for SDK development. Create version tags and releases
only when explicitly requested for distribution.

Keep Rust recognition, Windows input and the two C ABI crates independent. Safe
recognition consumers must not emit C exports or require rendering.
Rust owns state, matching, timing, recovery, geometry and presentation cadence.
Native adapters own resources and language scheduling. Coordinates increase down;
platform/view transforms stay at adapter or host boundaries.

Preserve exact matching, duplicate replacement, captured session/context snapshots,
consumed-input replay, ordered effects and final trace presentation before hiding.
Keep start retries and teardown lifetimes explicit. Native desktop probes
require explicit opt-in inside an owned isolated desktop. Never change global
sharing, permissions, TCC, credentials or real user data for a test.

C views borrow their owners. Consumers copy retained data before release or
before returning from a native callback.
Raw core-handle destruction only releases memory; hosts deliver close recovery
before release. Native input adapters own recovery of consumed input when stopping or
destroying; explicit stop makes failures observable. Keep independent
dynamic native binaries with exactly their declared exports and retained runtime notices.
Use `mise run prepare-native` before building against the macOS frameworks and
retain the generated receipts with the artifacts. Contributor and distribution
checks prepare the frameworks. Maintain SDK APIs, guides and consumers together.
Preserve dated release evidence.

Run `mise run check` for lint, Rust tests and C ABI fixtures. Use the distribution
setup in README.md for receipts, Rust documentation, installed consumers and Web
checks. Use injected effects and owned native fixtures. Compilation, local tests,
actual OS effects and exact-source CI are separate evidence. Do not repeat unchanged
successful checks or add tests that freeze private helper spelling.

## Test ownership

Rust is the authority for platform-neutral recognition, matching, recovery,
geometry, bounds and presentation timing. Put full boundary/parameter matrices
there. C tests cover ABI layout, malformed buffers, borrowed ownership and exports.
Web tests cover type, error and effect translation, command and snapshot
lifetimes, disposal and host scheduling. Native fixtures cover actual macOS
and Windows input and rendering resources. Move missing behavior coverage before
deleting a duplicate. Keep binding-specific and native regressions in their owning
layer. Use shared regression vectors to exercise actual binding contracts.

Run the Rust suite first for common behavior, then the affected adapter/consumer
checks. Finish changed native resource paths with an owned OS fixture.
GitHub-hosted Windows CI builds and tests x64. GitHub-hosted macOS checks prepare
native frameworks from source. Keep native desktop and permission probes in owned
isolated desktops. Test-only changes need no repeated native UI run when the
runtime and fixtures are byte-identical.
