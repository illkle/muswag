export PATH := $(HOME)/.cargo/bin:$(PATH)
export RUSTUP_TOOLCHAIN ?= stable
# macOS Make 3.81 looks up bare commands before applying the exported PATH.
CARGO ?= env cargo
SNAP_TEST := $(CARGO) test --locked -p muswag --features snap --bin muswag

.PHONY: run check snap
run:
	$(CARGO) run --locked -p muswag

snap:
	$(SNAP_TEST) $${FILTER:+"$$FILTER"}

# Keep Cargo invocations serial so they don't queue on the same target lock.
check:
	$(CARGO) fmt --all --check
	$(CARGO) clippy --locked --workspace --all-targets -- -D warnings
	$(CARGO) test --locked --workspace
	$(SNAP_TEST)
	$(CARGO) test --locked -p muswag-library --lib player::tests -- --ignored
