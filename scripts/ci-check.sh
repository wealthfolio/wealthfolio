#!/usr/bin/env bash
# Run local CI checks before commit/push.
# Usage:
#   bash scripts/ci-check.sh           # fast staged-only checks (commit mode)
#   bash scripts/ci-check.sh --full    # scoped PR CI checks (push mode)

set -euo pipefail

FULL=false
if [[ "${1:-}" == "--full" ]]; then
  FULL=true
  shift
fi

if [[ "$#" -ne 0 ]]; then
  echo "Usage: scripts/ci-check.sh [--full]" >&2
  exit 2
fi

REPO_ROOT="$(git -C "$(dirname "${BASH_SOURCE[0]}")/.." rev-parse --show-toplevel)"
cd "$REPO_ROOT"

changed_files() {
  if [[ "$FULL" == "false" ]]; then
    git diff --cached --name-only --diff-filter=ACMR 2>/dev/null || true
    return
  fi

  local base=""
  if git rev-parse --verify --quiet "@{upstream}" >/dev/null; then
    base="$(git merge-base HEAD "@{upstream}")"
  elif git rev-parse --verify --quiet origin/main >/dev/null; then
    base="$(git merge-base HEAD origin/main)"
  elif git rev-parse --verify --quiet main >/dev/null; then
    base="$(git merge-base HEAD main)"
  fi

  if [[ -n "$base" ]]; then
    git diff --name-only --diff-filter=ACMR "$base"...HEAD 2>/dev/null || true
  else
    git diff --name-only --diff-filter=ACMR HEAD~1...HEAD 2>/dev/null || true
  fi
}

CHANGED="$(changed_files)"

if [[ -z "$CHANGED" ]]; then
  exit 0
fi

RUN_RUST=false
RUN_FRONTEND=false
RUN_FORMATTING=false
STAGED_FORMAT_FILES=()
STAGED_LINT_FILES=()

while IFS= read -r file; do
  [[ -z "$file" ]] && continue
  [[ -f "$file" ]] || continue

  case "$file" in
    .github/workflows/*|.github/scripts/*|scripts/ci-check.sh|config/connect.defaults.json|config/timeouts.json|Dockerfile|.dockerignore|docker-compose*)
      RUN_RUST=true
      RUN_FRONTEND=true
      RUN_FORMATTING=true
      ;;
    apps/tauri/tauri.conf*|apps/server/src/api.rs)
      RUN_RUST=true
      RUN_FRONTEND=true
      ;;
    *.rs|Cargo.toml|Cargo.lock|rust-toolchain*|.cargo/*|crates/*/Cargo.toml|apps/*/Cargo.toml)
      RUN_RUST=true
      ;;
    *.ts|*.tsx|*.js|*.jsx|*.css|*.mjs|*.cjs|*.json)
      RUN_FRONTEND=true
      RUN_FORMATTING=true
      ;;
    *.md|*.mdx|*.yml|*.yaml)
      RUN_FORMATTING=true
      ;;
    package.json|pnpm-lock.yaml|pnpm-workspace.yaml|tsconfig*.json|vite.config.*|eslint.config.*|oxlint.config.*|oxfmt.config.*|.oxlintrc.*|.oxfmtrc.*|oxlint.base.json|postcss.config.*|tailwind.config.*|apps/frontend/*|packages/*/package.json)
      RUN_FRONTEND=true
      RUN_FORMATTING=true
      ;;
  esac

  case "$file" in
    *.ts|*.tsx|*.js|*.jsx|*.mjs|*.cjs|*.json|*.css|*.md|*.mdx|*.yml|*.yaml)
      STAGED_FORMAT_FILES+=("$file")
      ;;
  esac

  case "$file" in
    *.d.ts)
      ;;
    apps/frontend/src/*.ts|apps/frontend/src/*.tsx|packages/ui/src/*.ts|packages/ui/src/*.tsx|packages/addon-sdk/src/*.ts|packages/addon-sdk/src/*.tsx)
      STAGED_LINT_FILES+=("$file")
      ;;
  esac
done <<< "$CHANGED"

if [[ "$RUN_RUST" == "false" && "$RUN_FRONTEND" == "false" && "$RUN_FORMATTING" == "false" ]]; then
  exit 0
fi

ensure_tauri_dist() {
  if [[ ! -f dist/index.html ]]; then
    mkdir -p dist
    echo '<!DOCTYPE html><html><head></head><body></body></html>' > dist/index.html
  fi
}

# Fast commit mode: check only staged files so pre-commit stays under a few seconds.
if [[ "$FULL" == "false" ]]; then
  if [[ "$RUN_RUST" == "true" ]]; then
    echo "=== cargo fmt ===" >&2
    cargo fmt --all -- --check
  fi

  if [[ "${#STAGED_FORMAT_FILES[@]}" -gt 0 ]]; then
    echo "=== oxfmt (staged) ===" >&2
    pnpm exec oxfmt --check --no-error-on-unmatched-pattern "${STAGED_FORMAT_FILES[@]}"
  fi

  if [[ "${#STAGED_LINT_FILES[@]}" -gt 0 ]]; then
    echo "=== oxlint (staged) ===" >&2
    pnpm exec oxlint "${STAGED_LINT_FILES[@]}"
  fi

  exit 0
fi

if [[ "$RUN_RUST" == "true" ]]; then
  ensure_tauri_dist

  echo "=== cargo fmt ===" >&2
  cargo fmt --all -- --check

  echo "=== cargo clippy ===" >&2
  cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

  echo "=== cargo test ===" >&2
  if command -v cargo-nextest >/dev/null 2>&1; then
    CONNECT_API_URL=http://test.local cargo nextest run --locked --workspace --no-fail-fast
    cargo test --locked --workspace --doc
    cargo nextest run --locked -p wealthfolio-ai --features test-utils --no-fail-fast
  else
    CONNECT_API_URL=http://test.local cargo test --locked --workspace
    cargo test --locked -p wealthfolio-ai --features test-utils
  fi

  echo "=== cargo check (wealthfolio-server --release) ===" >&2
  cargo check --locked -p wealthfolio-server --release
fi

if [[ "$RUN_FRONTEND" == "true" ]]; then
  echo "=== pnpm build:types ===" >&2
  pnpm run build:types

  echo "=== pnpm format:check ===" >&2
  pnpm format:check

  echo "=== pnpm lint ===" >&2
  pnpm lint

  echo "=== pnpm type-check ===" >&2
  pnpm type-check

  echo "=== pnpm themes:check ===" >&2
  pnpm themes:check

  echo "=== pnpm test ===" >&2
  pnpm test

  echo "=== pnpm build ===" >&2
  pnpm build
elif [[ "$RUN_FORMATTING" == "true" ]]; then
  echo "=== pnpm format:check ===" >&2
  pnpm format:check
fi
