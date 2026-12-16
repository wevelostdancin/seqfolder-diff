#!/usr/bin/env bash
# Copies tracked .githooks into .git/hooks so hooks work with or without a global core.hooksPath.
set -euo pipefail
root=$(git rev-parse --show-toplevel)
src="$root/.githooks"
[ -d "$src" ] || { echo "нет каталога .githooks" >&2; exit 1; }
common=$(cd "$(git rev-parse --git-common-dir)" && pwd -P)
dst="$common/hooks"
mkdir -p "$dst"
for f in "$src"/*; do
  [ -f "$f" ] || continue
  name=$(basename "$f")
  cp "$f" "$dst/$name"
  chmod +x "$dst/$name"
  echo "hook: $dst/$name"
done
echo "готово: хуки установлены в $dst"