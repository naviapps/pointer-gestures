# Web package development and acceptance

To build a package, follow the [build instructions](WEB.md#build-and-verify).
The build accepts `--check-consumer` to check the binding and the installed npm
consumer, including its TypeScript declarations.

## Local checks

| Goal                                                                     | Command                                                         |
| ------------------------------------------------------------------------ | --------------------------------------------------------------- |
| Verify an existing package against the current checkout                  | `mise run verify-web-package`                                   |
| Test the Web Rust adapter                                                | `mise run --skip-tools check-web-source`                        |
| Test the verifier and Wasm runtime validation                            | `mise run check-web-verifier`                                   |
| Build and test the installed Node and TypeScript consumer and JS binding | `mise run check-web`                                            |
| Check an existing package in an isolated npm consumer                    | `mise run check-web-consumer -- "$sdk_package"`                 |
| Run the installed consumer and the JS binding tests                      | `mise run check-web-consumer -- --binding-tests "$sdk_package"` |
| Check only the installed TypeScript declarations                         | `mise run check-web-consumer -- --types-only "$sdk_package"`    |

If you skipped the build, fetch workspace dependencies with
`mise exec -- cargo fetch --locked` before the offline Web source or combined
checks. The consumer check accepts `POINTER_GESTURES_WEB_PACKAGE` as its default
package override and `TSC_BIN` as an absolute path to the pinned compiler.
Omit the package path to use the standard build output when no override is set.

To build from a verified source capture without Git metadata, supply its full
source commit as `POINTER_GESTURES_SOURCE_COMMIT` and its optional workspace
SHA-256 as `POINTER_GESTURES_SOURCE_FINGERPRINT`. A regular checkout reads the
commit from Git. The producer records the source identity and checks the
hashes of its source inputs through publication.

On macOS and Linux, `verify-web-package` uses the native Rust verifier and pinned
Node to check the source inputs, package contents and Wasm. Pass
`-- --output "$sdk_package"` to verify a package outside the default
`.web-build/package` directory.

The hosted distribution check on Linux x64 builds the package from source and
runs the JS binding tests and independent Node and TypeScript consumers. To run
the same check on Linux, use `mise run build-web-package -- --check-consumer`.

## Browser acceptance

On macOS ARM64, follow the
[development setup](DEVELOPMENT.md#development-setup) and use a clean,
committed checkout. The full gate compares packages built from the committed
revision in two source paths and exercises the installed Web SDK in Node,
TypeScript and headless Chromium.

```sh
mise run check-web-distribution
```

Use `-- --reproduce-only` to check reproducibility and Wasm validation without
running the consumer fixtures, or `-- --artifacts /absolute/path/outside/checkout`
to keep the full gate's browser evidence. To test an existing package in
Chromium only, pass the package and both pins. Omit the package and pin flags to
use the default build for the fixture's revision.

```sh
evidence_dir="$(mktemp -d)"
MISE_ENABLE_TOOLS=node,rust mise run check-web-browser -- \
  --artifacts "$evidence_dir" --package "$sdk_package" \
  --source-revision "$source_revision" --provenance-sha256 "$provenance_sha256"
```

Standalone browser acceptance writes a receipt, screenshots, traces and logs
under `web-browser` in the evidence directory. Without `--artifacts`, it prints
the temporary evidence path. The fixture loads the installed Web SDK over HTTP.
The desktop view uses a mouse and checks unexpected capture loss. The narrow
view uses Chromium's emulated touch input and checks pointer cancellation and
page scrolling outside the gesture canvas. Both views check drawing, the next
completed gesture and disposal.
