#!/usr/bin/env bash
# Enable main-branch protection on GitHub. Public repositories on the Free plan can use it.
set -uo pipefail

repo="${1:-}"
[ -n "$repo" ] || repo=$(gh repo view --json nameWithOwner -q .nameWithOwner 2>/dev/null || true)
[ -n "$repo" ] || { echo "protection: could not determine the repository" >&2; exit 0; }

body='{
  "required_status_checks": {
    "strict": true,
    "contexts": ["Format", "Clippy", "Test (ubuntu-latest)", "Test (macos-latest)", "Test (windows-latest)", "Commit lint"]
  },
  "enforce_admins": true,
  "required_pull_request_reviews": null,
  "restrictions": null,
  "allow_force_pushes": false,
  "allow_deletions": false
}'
err=$(mktemp)
trap 'rm -f "$err"' EXIT

if printf '%s' "$body" | gh api -X PUT "repos/$repo/branches/main/protection" --input - >/dev/null 2>"$err"; then
  echo "protection: main is protected (Format, Clippy, Test on 3 OSes, Commit lint; no force-push)"
else
  sed 's/^/protection: /' "$err" >&2
fi
