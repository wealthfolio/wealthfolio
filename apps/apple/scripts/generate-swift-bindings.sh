#!/usr/bin/env bash
# Generates the Swift bindings for crates/native-bridge on any host (macOS or
# Linux): builds the bridge as a host library and runs uniffi-bindgen in
# library mode over it.
#
# Usage: apps/apple/scripts/generate-swift-bindings.sh <out-dir> [--release]
set -euo pipefail

OUT_DIR="${1:?usage: generate-swift-bindings.sh <out-dir> [--release]}"
PROFILE="debug"
CARGO_PROFILE_FLAG=""
if [[ "${2:-}" == "--release" ]]; then
  PROFILE="release"
  CARGO_PROFILE_FLAG="--release"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
CRATE="wealthfolio-native-bridge"
case "$(uname -s)" in
  Darwin) DYLIB="libwealthfolio_bridge.dylib" ;;
  *) DYLIB="libwealthfolio_bridge.so" ;;
esac

cd "${REPO_ROOT}"
# shellcheck disable=SC2086
cargo build --locked -p "${CRATE}" --lib ${CARGO_PROFILE_FLAG}
mkdir -p "${OUT_DIR}"
cargo run --locked -q -p "${CRATE}" --features bindgen --bin uniffi-bindgen -- generate \
  --library "${REPO_ROOT}/target/${PROFILE}/${DYLIB}" \
  --language swift \
  --config "${REPO_ROOT}/crates/native-bridge/uniffi.toml" \
  --out-dir "${OUT_DIR}"
echo "Swift bindings written to ${OUT_DIR}"
