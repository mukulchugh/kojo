#!/bin/sh
# Plugin hook: run `kojo guard` (pass --post for the after step).
# Without the kojo CLI on PATH, a repo kojo does not manage passes (exit 0), and a repo it
# manages (kojo.json in the tree or at HEAD, the same test the guard uses) is refused, so a
# missing binary never switches the guard off where it matters.
if ! command -v kojo >/dev/null 2>&1; then
  root=$(git -C "${CLAUDE_PROJECT_DIR:-.}" rev-parse --show-toplevel 2>/dev/null) || exit 0
  [ -e "$root/kojo.json" ] || git -C "$root" cat-file -e HEAD:kojo.json 2>/dev/null || exit 0
  echo "kojo: $root is managed by kojo (kojo.json) but the kojo CLI is not on PATH, so every step is refused. FIX: install the kojo CLI (README: Install the CLI and guard)." >&2
  exit 2
fi
kojo guard "$@" || exit 2
