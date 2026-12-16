#!/usr/bin/env bash
# Single verification entry point for local runs and CI: check | fast | fix
set -euo pipefail

if ! command -v cargo >/dev/null 2>&1 && [ -x "${HOME}/.cargo/bin/cargo" ]; then
  export PATH="${HOME}/.cargo/bin:${PATH}"
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
mode="${1:-check}"

run_step() {
  local step="$1"
  shift
  echo "== $step"
  "$@" || { echo "FAILED: $step" >&2; exit 1; }
}

case "$mode" in
  fix)
    run_step "cargo fmt" cargo fmt --all
    ;;
  fast)
    run_step "cargo fmt --check" cargo fmt --all -- --check
    run_step "cargo clippy" cargo clippy --all-targets --all-features --locked -- -D warnings
    ;;
  check)
    run_step "cargo fmt --check" cargo fmt --all -- --check
    run_step "cargo clippy" cargo clippy --all-targets --all-features --locked -- -D warnings
    run_step "cargo test" cargo test --all-targets --locked
    run_step "cargo build" cargo build --locked
    ;;
  *)
    echo "usage: scripts/check.sh <check|fast|fix>" >&2
    exit 2
    ;;
esac

echo "ALL CHECKS PASSED ($mode)"
