---
name: kojo-init
description: "Make this repo Kojo-ready in one run: kojo.json (detected, never overwritten), staging branch, labels, branch naming, PR template, agent rules and the Linear team link."
---

Load the `kojo-setup` skill. Run its script in dry-run first, summarize the changes in two lines, then apply. Pass `--team`, `--base`, `--owner` only if the user gave them. Do not use `--protect` unless asked. Then run `kojo-check.py config --repo-root .` and show its `FIX:` lines. Run `--baseline` only after the owner says yes.
