# VDITerm — a Windows terminal for virtual desktops without a GPU.
#
#   make setup    install tools and the pre-push hook
#   make test     run the tests
#   make check    everything CI gates on; run before push or tag

SHELL   := /bin/bash
TARGET  := x86_64-pc-windows-gnu
RUN     := mise exec --
BUILT   := target/$(TARGET)/release
VERSION ?=
CURRENT  = $(shell sed -n 's/^version = "\(.*\)"$$/\1/p' Cargo.toml)

# WSL only: where `make dist` puts VDITerm.exe, and what `make drive` does.
WINDOWS ?= /mnt/c/Users/$(USER)/Downloads/VDITerm
WHAT    ?= features

export CARGO_PROFILE_RELEASE_LTO           ?= false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS ?= 16

LINT_RUST := 1.100.1

.DEFAULT_GOAL := help
.PHONY: help setup build unit test test-windows drive dist lint fmt check clean package release bump

help: ## Show this help
	@grep -E '^[a-zA-Z0-9_-]+:.*?## ' $(MAKEFILE_LIST) \
		| awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-12s\033[0m %s\n", $$1, $$2}'

setup: ## Install tools and the pre-push hook
	mise install
	git config core.hooksPath .githooks

build: ## Build VDITerm.exe
	$(RUN) cargo zigbuild --release --target $(TARGET)

unit: ## Build the unit tests as a Windows program, build/unit/unit.exe
	$(RUN) scripts/build-unit.sh $(TARGET) build/unit

test: ## Unit and integration tests; on a Mac they run in a Linux container
ifeq ($(shell uname),Linux)
	$(RUN) cargo test --no-fail-fast
else
	docker build --quiet --tag vditerm-test --build-arg RUST=$(LINT_RUST) tests
	docker run --rm --volume "$(CURDIR)":/src --workdir /src \
		--env CARGO_HOME=/src/target/cargo --env CARGO_TARGET_DIR=/src/target/linux \
		--env RUSTUP_TOOLCHAIN=$(LINT_RUST) vditerm-test cargo test --no-fail-fast
endif

test-windows: unit ## WSL only: the unit tests on Windows
	scripts/test-windows.sh build/unit/unit.exe $(WINDOWS)/test

drive: ## WSL only: use real windows, one for each word of WHAT="features stress-held"
	WINDOWS=$(WINDOWS) TARGET=$(TARGET) $(RUN) scripts/drive.sh $(WHAT)

dist: build ## WSL only: put VDITerm.exe in the Windows Downloads folder
	scripts/dist.sh $(BUILT)/VDITerm.exe $(WINDOWS)/VDITerm.exe

lint: ## Format and lint checks (run here and in pre-push, not in CI)
	$(RUN) cargo +$(LINT_RUST) fmt --check
	$(RUN) cargo +$(LINT_RUST) clippy --all-targets --target $(TARGET) --target x86_64-unknown-linux-musl -- -D warnings
	@git diff --quiet HEAD && git rev-parse 'HEAD^{tree}' >"$$(git rev-parse --git-path lint-ok)" || true

fmt: ## Format in place, with the same rustfmt lint checks against
	$(RUN) cargo +$(LINT_RUST) fmt

check: lint test ## Everything CI gates on

clean: ## Remove build output
	rm -rf build target

package: build ## Put the files of a release in build/package
	$(RUN) scripts/package.sh $(BUILT)/VDITerm.exe $(CURRENT) build/package

release: check ## Shipping build; needs VERSION=x.y.z, the same as in Cargo.toml
	@test "$(VERSION)" = "$(CURRENT)" || { echo "VERSION has to be $(CURRENT), the version in Cargo.toml" >&2; exit 2; }
	$(MAKE) package CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1

bump: ## Set the version in Cargo.toml and Cargo.lock; needs VERSION=x.y.z
	@test -n "$(VERSION)" || { echo "VERSION is required: make bump VERSION=x.y.z" >&2; exit 2; }
	perl -pi -e 's/^version = ".*"$$/version = "$(VERSION)"/' Cargo.toml
	$(RUN) cargo update --package VDITerm --offline
