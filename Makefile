SDK_TOOLING ?= mise run sdk-tooling --
BROWSER_OPTIONS = $${BROWSER_ARTIFACTS:+--artifacts "$$BROWSER_ARTIFACTS"}
SWIFT_STRICT_FLAGS := -Xswiftc -warnings-as-errors
ARTIFACTS := $(CURDIR)/Artifacts
WEB_MANIFEST := bindings/web/rust/Cargo.toml
override dotnet_interop_goals := $(filter check-distribution check-dotnet,$(MAKECMDGOALS))
# Pass checkout and evidence paths without shell reinterpretation.
override ARTIFACTS := $(value ARTIFACTS)
override BROWSER_ARTIFACTS := $(value BROWSER_ARTIFACTS)
export ARTIFACTS BROWSER_ARTIFACTS

.DEFAULT_GOAL := check
.PHONY: check check-source check-ci-source test-managed test-rust check-distribution test-distribution-tools check-docs check-header check-native generate-header test-consumer check-rust-consumer check-c-consumer native test-ffi check-dotnet check-windows check-web check-web-source check-web-types check-web-reproducibility check-web-browser check-web-distribution build build-release clean format lint test

check: check-source test test-consumer

check-source: lint test-rust test-ffi test-managed

check-ci-source: check-source
	cargo fetch --locked --manifest-path $(WEB_MANIFEST)
	$(MAKE) check-web-source

check-distribution: test-distribution-tools check-native check-docs build-release \
  check-rust-consumer check-c-consumer check-dotnet

test-consumer:
	$(SDK_TOOLING) swift-consumer

check-rust-consumer:
	$(SDK_TOOLING) python -m distribution.rust_consumer

# Keep header preparation ordered when other checks share this invocation.
check-c-consumer: | $(if $(filter-out check-c-consumer,$(MAKECMDGOALS)),check-header)
	$(SDK_TOOLING) python -m distribution.c_consumer

test-distribution-tools:
	$(SDK_TOOLING) python -m unittest discover -s distribution/tests

check-docs:
	RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked --offline

ifneq ($(filter check-distribution check-native,$(MAKECMDGOALS)),)
# Native verification prepares and checks the same declarations.
check-header check-dotnet: check-native
else
check-header:
	$(SDK_TOOLING) c-headers check
endif

generate-header:
	$(SDK_TOOLING) c-headers generate

check-native:
	$(SDK_TOOLING) xcframework --verify

test-rust:
	cargo test --workspace --locked --offline
	cargo clippy --workspace --all-targets --locked --offline -- -D warnings

native:
	$(SDK_TOOLING) xcframework

# The maintained C callers use ASan; the prebuilt Rust frameworks do not.
# Managed interop compiles the same static assertions when reporting layouts.
test-ffi: check-header
	mkdir -p .native-build
	@set -e; work=$$(mktemp -d .native-build/c-ffi.XXXXXXXX); \
	trap 'rm -rf -- "$$work"' 0; \
	for kind in recognition rendering; do \
	  if [ "$$kind" = recognition ]; then module=CPointerGestureRecognition; else module=CPointerGestureRendering; fi; \
	  ffi="crates/$$kind-ffi"; \
	  framework="$$ARTIFACTS/$$module.xcframework/macos-arm64_x86_64"; \
	  set -- -std=c11 -Wall -Wextra -Werror "-I$$ffi/include"; \
	  $(if $(dotnet_interop_goals),,xcrun clang "$$@" -fsyntax-only "$$ffi/tests/c/layout.c";) \
	  xcrun clang "$$@" -fsanitize=address "$$ffi/tests/c/ownership.c" -F"$$framework" -framework "$$module" -Xlinker -rpath -Xlinker "$$framework" -o "$$work/$$kind-ownership"; \
	  "$$work/$$kind-ownership"; \
	done

check-dotnet:
	$(SDK_TOOLING) python -m distribution.verify_dotnet $(if $(filter check-native,$^),--verified-frameworks)

check-windows:
	$(SDK_TOOLING) python -m distribution.windows_sdk check

# Web tools and dependencies remain independent of native consumer validation.
check-web: check-web-source
	$(SDK_TOOLING) python -m distribution.npm_package
	node distribution/verify_web_consumer.mjs --binding-tests

check-web-distribution: check-web-source
	$(SDK_TOOLING) python -m distribution.verify_web_reproducibility --with-consumers $(BROWSER_OPTIONS)

check-web-source:
	cargo test --manifest-path $(WEB_MANIFEST) --locked --offline
	cargo clippy --manifest-path $(WEB_MANIFEST) --all-targets --features web --locked --offline -- -D warnings

check-web-types:
	node distribution/verify_web_consumer.mjs --types-only

check-web-reproducibility:
	$(SDK_TOOLING) python -m distribution.verify_web_reproducibility

check-web-browser:
	$(SDK_TOOLING) python -m distribution.verify_web_browser $(BROWSER_OPTIONS)

build:
	swift build $(SWIFT_STRICT_FLAGS)

build-release:
	swift build -c release $(SWIFT_STRICT_FLAGS)

clean:
	$(SDK_TOOLING) clean .build target .native-build fixtures/consumers/swift/.build \
	  bindings/web/rust/target .web-build fixtures/acceptance/browser/node_modules \
	  bindings/dotnet/examples/windows/bin bindings/dotnet/examples/windows/obj \
	  bindings/dotnet/src/NaviApps.PointerGestures.Recognition/bin \
	  bindings/dotnet/src/NaviApps.PointerGestures.Recognition/obj \
	  bindings/dotnet/src/NaviApps.PointerGestures.Rendering/bin \
	  bindings/dotnet/src/NaviApps.PointerGestures.Rendering/obj \
	  bindings/dotnet/tests/NaviApps.PointerGestures.Recognition.Tests/bin \
	  bindings/dotnet/tests/NaviApps.PointerGestures.Recognition.Tests/obj \
	  bindings/dotnet/tests/NaviApps.PointerGestures.Rendering.Tests/bin \
	  bindings/dotnet/tests/NaviApps.PointerGestures.Rendering.Tests/obj

format:
	$(SDK_TOOLING) quality format --dotnet

lint:
	$(SDK_TOOLING) quality check --dotnet

test:
	swift test $(SWIFT_STRICT_FLAGS)

ifneq ($(dotnet_interop_goals),)
# Interop acceptance already builds the same managed solution.
test-managed: check-dotnet
else
# A persistent .NET server can keep Make's jobserver pipe open after the build.
test-managed:
	dotnet build --disable-build-servers --configuration Release bindings/dotnet/NaviApps.PointerGestures.slnx
endif
