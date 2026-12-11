---
name: kojo-setup
description: "Makes a repo Kojo-ready in one idempotent run: .kojo/kojo.json, a managed rules block in AGENTS.md and CLAUDE.md, a PR template, the staging branch and every Kojo label. Use when a repo has no .kojo/kojo.json, when the owner says set up Kojo or runs /kojo-init, or to refresh labels after a Kojo upgrade. Do not use for Linear workspace settings, for branch protection the owner did not ask for, or for per-card work (use kojo-intake-triage)."
---

# Kojo Setup

Station: Desk (runs it for the owner) in any repo that adopts Kojo.
Credit: adapted from mattpocock/skills `setup-matt-pocock-skills` (MIT, (c) 2026 Matt Pocock). The question flow became one idempotent script with Kojo defaults.

## Contract

- **Inputs:** a git repo with a GitHub `origin`; the Linear team key (`--team`, for example `DESK`); optional `--base` (default `staging`) and `--owner`.
- **Output:** the script's `wrote / kept / synced / created / skipped` lines, reported as a short list.
- **Invariants:** no auto-merge (`autoMerge: false`); PRs target staging; the owner alone merges, releases and runs migrations; an owner-edited config is kept unless `--force`; no secrets written; nothing installed.
- **Terminal states:** `PASS` (script exit 0 and a rerun prints `changes: 0`) or a `needs-mukul` note naming each skipped step and the access it needs.

## Steps

1. Confirm the repo: `git rev-parse --show-toplevel` and `git remote get-url origin`.
2. Preview: run [`scripts/kojo-setup.sh`](scripts/kojo-setup.sh) `--dry-run --team <KEY>`. Tell the owner in two lines what will change.
3. Apply: same command without `--dry-run`. Add `--base <branch>` or `--owner <login>` only when they differ from the defaults.
4. Add `--protect` only when the owner asked for branch protection. It needs admin rights and may need a paid plan.
5. Rerun once. The second run must change nothing (idempotence proof).

## What it writes

| Step | Result |
|---|---|
| Config | `.kojo/kojo.json`: team, branch pattern `kojo/<KEY>-<id>-<slug>`, base, `autoMerge: false`, owner, caps (WIP 5, slice 1,000 lines, 3 review and 3 CI-fix rounds) |
| Agent rules | Marked Kojo block in `AGENTS.md` and `CLAUDE.md`, replaced in place on rerun |
| PR template | `.github/pull_request_template.md` only if the repo has none |
| Staging | Creates `staging` from the default branch if missing |
| Labels | route, tier, flag, station, origin, three risk axes, `agent-authored`, `needs-mukul`, `kojo:stop` |

Linear's GitHub integration is a workspace setting the script cannot flip. If the Linear connector is available, check that the team exists and say whether PR links appear.

## Checks

```bash
bash scripts/kojo-setup.sh --team DESK | tail -1     # first run: "changes: N"
bash scripts/kojo-setup.sh --team DESK | tail -1     # rerun must print "changes: 0" (idempotent)
jq -e '.autoMerge == false and .prTarget == "staging" and .caps.wipWaitingOnOwner == 5' .kojo/kojo.json
```

## Failure modes

- Hardcoding a team key in branch names instead of passing `--team`: Linear stops linking PRs.
- Reporting "done" when remote steps were skipped (no `gh`, not signed in). Say what was skipped.
- Running `--protect` because it "seems safer". It changes shared settings: owner only.

## Never

Merge, push to main or staging, or run a migration. Overwrite an owner-edited config without `--force`. Put secrets in any file. Install anything.
