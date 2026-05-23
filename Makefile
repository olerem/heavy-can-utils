NETWORK_DIR ?= /etc/systemd/network
CONTRIB_NET ?= contrib/systemd/network

.PHONY: all release lint fmt audit test coverage

all: fmt lint audit test

release:
	cargo build --release

lint:
	cargo clippy --workspace --all-targets -- -D warnings

fmt:
	cargo +nightly fmt --all -- --check

audit:
	cargo deny check

test:
	cargo test
	cargo +nightly miri test -p heavy-can-core
	@echo ""
	@echo "=== Running UAPI Validation Against Kernel Headers ==="
	HEAVY_CAN_VALIDATE_UAPI=1 cargo test --features uapi-validation -p heavy-can-core

coverage:
	@echo "Checking for cargo-tarpaulin..."
	@cargo tarpaulin --version >/dev/null 2>&1 || cargo install cargo-tarpaulin
	@echo "Running coverage tests..."
	cargo tarpaulin --ignore-tests --out Html

.PHONY: install-vcan
install-vcan:
	@echo "Installing systemd-networkd vcan configurations..."
	sudo cp $(CONTRIB_NET)/*.netdev $(CONTRIB_NET)/*.network $(NETWORK_DIR)/
	sudo networkctl reload || sudo systemctl restart systemd-networkd
	@echo "Verify interfaces are up: networkctl status vcan-pt vcan-iso vcan-cab"

.PHONY: uninstall-vcan
uninstall-vcan:
	@echo "Removing systemd-networkd vcan configurations..."
	sudo rm -f $(NETWORK_DIR)/80-vcan-pt.* $(NETWORK_DIR)/81-vcan-iso.* $(NETWORK_DIR)/82-vcan-cab.*
	sudo ip link delete vcan-pt || true
	sudo ip link delete vcan-iso || true
	sudo ip link delete vcan-cab || true
	sudo networkctl reload || sudo systemctl restart systemd-networkd