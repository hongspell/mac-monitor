#!/bin/bash
# Installs the repository's git hooks into this clone (all of its worktrees).
set -euo pipefail
cd "$(dirname "$0")/.."
hooks="$(git rev-parse --git-common-dir)/hooks"
mkdir -p "$hooks"
install -m 755 .githooks/pre-push "$hooks/pre-push"
echo "installed $hooks/pre-push"
