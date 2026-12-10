#!/usr/bin/env bash
# Builds the Rust bridge (crates/native-bridge) for every Apple target,
# generates its Swift bindings, and packages WealthfolioBridgeFFI.xcframework
# for the WealthfolioKit Swift package.
#
# Usage (macOS with Xcode and rustup):
#   apps/apple/scripts/build-xcframework.sh [--debug]
#
# Outputs (git-ignored):
#   apps/apple/WealthfolioKit/WealthfolioBridgeFFI.xcframework
#   apps/apple/WealthfolioKit/Sources/WealthfolioBridge/WealthfolioBridge.swift
set -euo pipefail

PROFILE="release"
CARGO_PROFILE_FLAG="--release"
if [[ "${1:-}" == "--debug" ]]; then
  PROFILE="debug"
  CARGO_PROFILE_FLAG=""
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APPLE_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${APPLE_DIR}/../.." && pwd)"
KIT_DIR="${APPLE_DIR}/WealthfolioKit"
BUILD_DIR="${APPLE_DIR}/build/bridge"
CRATE="wealthfolio-native-bridge"
LIB="libwealthfolio_bridge"
FFI_MODULE="WealthfolioBridgeFFI"

IOS_TARGETS=(aarch64-apple-ios)
IOS_SIM_TARGETS=(aarch64-apple-ios-sim)
MACOS_TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "error: building the XCFramework needs macOS with Xcode." >&2
  exit 1
fi
command -v xcodebuild >/dev/null || { echo "error: xcodebuild not found" >&2; exit 1; }

# Deployment targets are passed to the C builds (SQLCipher, OpenSSL) as well.
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-26.0}"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-26.0}"

cd "${REPO_ROOT}"
rustup target add "${IOS_TARGETS[@]}" "${IOS_SIM_TARGETS[@]}" "${MACOS_TARGETS[@]}"

for target in "${IOS_TARGETS[@]}" "${IOS_SIM_TARGETS[@]}" "${MACOS_TARGETS[@]}"; do
  echo "==> Building ${CRATE} for ${target} (${PROFILE})"
  # shellcheck disable=SC2086
  cargo build --locked -p "${CRATE}" --lib ${CARGO_PROFILE_FLAG} --target "${target}"
done

lib_path() { echo "${REPO_ROOT}/target/$1/${PROFILE}/${LIB}.a"; }

rm -rf "${BUILD_DIR}"
mkdir -p "${BUILD_DIR}/headers" "${BUILD_DIR}/macos" "${BUILD_DIR}/bindings"

echo "==> Generating Swift bindings"
if [[ "${PROFILE}" == "release" ]]; then
  "${SCRIPT_DIR}/generate-swift-bindings.sh" "${BUILD_DIR}/bindings" --release
else
  "${SCRIPT_DIR}/generate-swift-bindings.sh" "${BUILD_DIR}/bindings"
fi

cp "${BUILD_DIR}/bindings/${FFI_MODULE}.h" "${BUILD_DIR}/headers/"
# Xcode finds a framework's module map only under this name.
cp "${BUILD_DIR}/bindings/${FFI_MODULE}.modulemap" "${BUILD_DIR}/headers/module.modulemap"

echo "==> Combining macOS slices"
lipo -create "$(lib_path aarch64-apple-darwin)" "$(lib_path x86_64-apple-darwin)" \
  -output "${BUILD_DIR}/macos/${LIB}.a"

echo "==> Creating ${FFI_MODULE}.xcframework"
rm -rf "${KIT_DIR}/${FFI_MODULE}.xcframework"
xcodebuild -create-xcframework \
  -library "$(lib_path aarch64-apple-ios)" -headers "${BUILD_DIR}/headers" \
  -library "$(lib_path aarch64-apple-ios-sim)" -headers "${BUILD_DIR}/headers" \
  -library "${BUILD_DIR}/macos/${LIB}.a" -headers "${BUILD_DIR}/headers" \
  -output "${KIT_DIR}/${FFI_MODULE}.xcframework"

mkdir -p "${KIT_DIR}/Sources/WealthfolioBridge"
cp "${BUILD_DIR}/bindings/WealthfolioBridge.swift" "${KIT_DIR}/Sources/WealthfolioBridge/"

echo "==> Done"
echo "    ${KIT_DIR}/${FFI_MODULE}.xcframework"
echo "    ${KIT_DIR}/Sources/WealthfolioBridge/WealthfolioBridge.swift"
