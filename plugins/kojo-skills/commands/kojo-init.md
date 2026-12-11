---
name: kojo-init
description: "Make this repo Kojo-ready in one run: staging branch, labels, branch naming, PR template, agent rules and the Linear team link."
---

Load the `kojo-setup` skill. Run its script in dry-run first, summarize the changes in two lines, then apply. Pass `--team`, `--base`, `--owner` only if the user gave them. Do not use `--protect` unless asked.
