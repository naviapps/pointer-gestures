SDK_TOOLING ?= mise run sdk-tooling --
BROWSER_OPTIONS = $${BROWSER_ARTIFACTS:+--artifacts "$$BROWSER_ARTIFACTS"}
SWIFT_STRICT_FLAGS := -Xswiftc -warnings-as-errors
ARTIFACTS := $(CURDIR)/Artifacts
WEB_PACKAGE := pointer-gestures-wasm
# Pass checkout and evidence paths without shell reinterpretation.
override ARTIFACTS := $(value ARTIFACTS)
override BROWSER_ARTIFACTS := $(value BROWSER_ARTIFACTS)
export ARTIFACTS BROWSER_ARTIFACTS

.DEFAULT_GOAL := check
.PHONY: check check-source check-bindings test-rust check-distribution test-distribution-tools check-docs check-header check-native generate-header test-consumer check-rust-consumer check-c-consumer native prepare-native test-ffi check-windows check-web check-web-source check-web-types check-web-reproducibility check-web-browser check-web-distribution test-web-package build build-release clean format lint test

check: check-source check-bindings test test-consumer

check-source: test-rust

check-bindings: lint test-ffi

check-distribution: test-distribution-tools check-docs build-release \
  check-rust-consumer check-c-consumer test-ffi

test-consumer: prepare-native
	$(SDK_TOOLING) swift-consumer

check-rust-consumer:
	$(SDK_TOOLING) python -m distribution.rust_consumer

check-c-consumer: prepare-native
	$(SDK_TOOLING) python -m distribution.c_consumer

test-distribution-tools:
	$(SDK_TOOLING) python -m unittest discover -s distribution/tests

check-docs:
	RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked --offline

check-header:
	$(SDK_TOOLING) c-headers check

generate-header:
	$(SDK_TOOLING) c-headers generate

check-native:
	$(SDK_TOOLING) xcframework --verify

test-rust:
	cargo fmt --all -- --check
	cargo test --workspace --features $(WEB_PACKAGE)/web --locked --offline
	cargo clippy --workspace --all-targets --features $(WEB_PACKAGE)/web --locked --offline -- -D warnings

native: prepare-native

prepare-native:
	$(SDK_TOOLING) xcframework --ensure

# The maintained C callers use ASan; the prebuilt Rust frameworks do not.
test-ffi: prepare-native
	mkdir -p .native-build
	@set -e; work=$$(mktemp -d .native-build/c-ffi.XXXXXXXX); \
	trap 'rm -rf -- "$$work"' 0; \
	for kind in recognition rendering; do \
	  if [ "$$kind" = recognition ]; then module=CPointerGestureRecognition; else module=CPointerGestureRendering; fi; \
	  ffi="crates/$$kind-ffi"; \
	  framework="$$ARTIFACTS/$$module.xcframework/macos-arm64_x86_64"; \
	  set -- -std=c11 -Wall -Wextra -Werror "-I$$ffi/include"; \
	  xcrun clang "$$@" -fsyntax-only "$$ffi/tests/c/layout.c"; \
	  xcrun clang "$$@" -fsanitize=address "$$ffi/tests/c/ownership.c" -F"$$framework" -framework "$$module" -Xlinker -rpath -Xlinker "$$framework" -o "$$work/$$kind-ownership"; \
	  "$$work/$$kind-ownership"; \
	done

check-windows: export RUSTUP_AUTO_INSTALL := 0
check-windows: generate-header
	cargo check --workspace --all-targets --locked --offline --target x86_64-pc-windows-msvc
	@if command -v clang >/dev/null; then \
	  set -e; for kind in recognition rendering; do \
	    clang --target=x86_64-pc-windows-msvc -std=c11 -ffreestanding -fsyntax-only \
	      "-Icrates/$$kind-ffi/include" "crates/$$kind-ffi/tests/c/layout.c"; \
	  done; \
	else printf '%s\n' 'Clang unavailable. Run Windows native acceptance to check C layouts.'; fi

# Web tools and dependencies remain independent of native consumer validation.
check-web: check-web-source test-web-package
	$(SDK_TOOLING) python -m distribution.npm_package
	node distribution/verify_web_consumer.mjs --binding-tests

check-web-distribution: check-web-source test-web-package
	$(SDK_TOOLING) python -m distribution.verify_web_reproducibility --with-consumers $(BROWSER_OPTIONS)

check-web-source:
	cargo test -p $(WEB_PACKAGE) --features web --locked --offline
	cargo clippy -p $(WEB_PACKAGE) --all-targets --features web --locked --offline -- -D warnings

test-web-package:
	node --test distribution/tests/web_package.test.mjs

check-web-types:
	node distribution/verify_web_consumer.mjs --types-only

check-web-reproducibility:
	$(SDK_TOOLING) python -m distribution.verify_web_reproducibility

check-web-browser:
	$(SDK_TOOLING) python -m distribution.verify_web_browser $(BROWSER_OPTIONS)

build build-release test: export SDK_TOOLING_LOCAL_FRAMEWORKS := 1

build: prepare-native
	swift build $(SWIFT_STRICT_FLAGS)

build-release: prepare-native
	swift build -c release $(SWIFT_STRICT_FLAGS)

clean:
	$(SDK_TOOLING) clean .build target .native-build Artifacts fixtures/consumers/swift/.build \
	  bindings/web/rust/target .web-build fixtures/acceptance/browser/node_modules

format:
	$(SDK_TOOLING) quality format

lint:
	$(SDK_TOOLING) quality check

test: prepare-native
	swift test $(SWIFT_STRICT_FLAGS)
