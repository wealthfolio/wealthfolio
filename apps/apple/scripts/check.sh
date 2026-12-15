#!/usr/bin/env bash
# Every check the native app has, in one run, for work that is tested locally.
#
# Usage (macOS with Xcode, rustup and Node):
#   apps/apple/scripts/check.sh            the checks that need no app build
#   apps/apple/scripts/check.sh --build    also compiles the Mac and iPhone apps
#
# It runs, stopping at the first failure:
#   1. the theme file is what generate-themes.py writes from the web themes
#   2. the design ratchet (text sizes, colours, gain percentages) and its tests
#   3. the Swift package's tests
#   4. the Rust bridge's tests
#   5. with --build: both app targets compile, unsigned
#
# The Swift tests and the app builds need the bridge built first
# (apps/apple/scripts/build-xcframework.sh); --build also needs the add-on
# host and the string catalog (see the README). Anything after --build is
# passed to xcodebuild, for a bundle identifier or build folder of your own.
set -euo pipefail

cd "$(dirname "$0")/../../.."

build=false
if [ "${1:-}" = "--build" ]; then
  build=true
  shift
fi

step() { printf '\n== %s\n' "$1"; }

step "Themes match the web definitions"
python3 apps/apple/scripts/generate-themes.py --check

step "Design ratchet"
node --test scripts/design-ratchet-swift.test.mjs
node scripts/design-ratchet.mjs

if [ ! -d apps/apple/WealthfolioKit/WealthfolioBridgeFFI.xcframework ]; then
  echo "The bridge is not built: run apps/apple/scripts/build-xcframework.sh first." >&2
  exit 1
fi

step "Swift tests"
(cd apps/apple/WealthfolioKit && swift test)

step "Rust bridge tests"
CONNECT_API_URL=http://test.local cargo test --locked -p wealthfolio-native-bridge

if $build; then
  cd apps/apple
  xcodegen generate
  step "Mac app compiles"
  xcodebuild -project Wealthfolio.xcodeproj -scheme Wealthfolio-macOS -configuration Debug \
    -destination 'platform=macOS' CODE_SIGNING_ALLOWED=NO "$@" build -quiet
  step "iPhone app compiles"
  # The bridge has no Intel simulator slice.
  xcodebuild -project Wealthfolio.xcodeproj -scheme Wealthfolio-iOS -configuration Debug \
    -destination 'generic/platform=iOS Simulator' ARCHS=arm64 CODE_SIGNING_ALLOWED=NO "$@" build -quiet
fi

printf '\nAll checks passed.\n'
