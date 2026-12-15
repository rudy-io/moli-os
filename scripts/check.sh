#!/bin/sh
# Garde-fou unique : format, lints stricts, tests, catalogue, fuites. Lancé dans l'image de dev.
set -eu
mkdir -p web/dist
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
# A build without any brick stays clean (docs/BRIQUES.md).
cargo clippy -p moli-os --locked --no-default-features -- -D warnings
cargo test --workspace --locked -q
# Keep the locally maintained protocol fixes and the sans-IO BTP engine covered, without BLE system libraries.
cargo fmt --manifest-path vendor/matter-rust/Cargo.toml --all -- --check
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}" cargo test \
    --manifest-path vendor/matter-rust/Cargo.toml --locked --no-default-features \
    -p matter-controller -p matter-interaction -p matter-commissioning -p matter-ble --lib -q
cargo run -q --locked -p moli-os -- catalogue check integrations
sh scripts/test-vendor-leak-guard.sh
sh scripts/leak-check.sh
