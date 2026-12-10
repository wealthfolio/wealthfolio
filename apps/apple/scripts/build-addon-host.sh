#!/usr/bin/env bash
# Builds the add-on host page the app loads in its add-on web view: the web
# app's add-on host code (apps/frontend/src/addons), unchanged, with Tauri's
# modules swapped for the app's message channel (AddonHost/src/shims), plus the
# sandbox runtime every add-on iframe loads. See docs/addons.md.
#
# Usage: apps/apple/scripts/build-addon-host.sh
# Output (git-ignored): apps/apple/build/AddonHost, bundled into the app as AddonHost/
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APPLE_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
FRONTEND_DIR="$(cd "${APPLE_DIR}/../frontend" && pwd)"
DIST="${APPLE_DIR}/build/AddonHost"

cd "${FRONTEND_DIR}"
# The same runtime the desktop app ships (public/__generated__, git-ignored).
BUILD_TARGET=tauri pnpm --silent build:addon-sandbox-runtime
pnpm --silent exec vite build --logLevel warn --config ../apple/AddonHost/vite.config.mjs

mkdir -p "${DIST}/__generated__"
cp public/__generated__/addon-sandbox-runtime.js public/__generated__/addon-sandbox-runtime.css \
  "${DIST}/__generated__/"
echo "Add-on host built in ${DIST}"
