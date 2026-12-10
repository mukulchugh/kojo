---
name: kojo-setup
description: "Use once on a fresh repo, or when .kojo/kojo.json is missing, to make it Kojo-ready with no manual steps: staging branch, labels, branch naming, PR template, agent rules and the Linear KOJO team link. Safe to rerun."
---

# Kojo Setup

Station: Desk (runs it for the owner), any repo that adopts Kojo.
Credit: adapted from mattpocock/skills `setup-matt-pocock-skills` (MIT, (c) 2026 Matt Pocock). The question flow became one idempotent script with Kojo defaults.

Goal: after one run, any agent in this repo follows the Kojo rules without being told.

## Run it

1. Check the repo: `git rev-parse --show-toplevel` and `git remote get-url origin`.
2. Preview: run `scripts/kojo-setup.sh --dry-run` (the script sits next to this file, under the plugin's `skills/kojo-setup/`). Tell the owner in two lines what will change.
3. Apply: run `scripts/kojo-setup.sh`. Add `--team <KEY>` if the Linear team key is not `KOJO`, `--base <branch>` if the staging branch has another name, `--owner <login>` if the owner is not the repo owner.
4. Add `--protect` only if the owner asked for branch protection (PR required, no force push, no delete on staging and the default branch). It needs admin rights.
5. Report the script's output in a short list: wrote, kept, created.

## What it does

| Step | Result |
|---|---|
| Config | `.kojo/kojo.json` with team, staging target, branch pattern, `autoMerge: false`, owner |
| Agent rules | A marked Kojo block in `AGENTS.md` and `CLAUDE.md`, replaced in place on rerun |
| PR template | `.github/pull_request_template.md` if the repo has none |
| Staging | Creates the `staging` branch from the default branch if missing |
| Labels | route, tier, flag, station and origin labels, created or updated |
| Linear | Records team `KOJO` in the config. Branch names carry `KOJO-<id>`, so Linear links PRs to cards |

Without `gh` or sign-in the script still does the local steps and says exactly what it skipped.

## The one thing a script cannot do

Turning on Linear's GitHub integration is a workspace setting inside Linear. If the Linear connector is available, check that team `KOJO` exists and say whether PR links appear. If not, say so in one line.

## Never

Merge, push to main or staging, or run a migration. Overwrite a config the owner edited (the script keeps it unless `--force`). Put secrets in any file it writes. Install anything.
