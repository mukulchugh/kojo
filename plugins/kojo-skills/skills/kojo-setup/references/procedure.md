# Kojo Setup: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. Confirm the repo: `git rev-parse --show-toplevel` and `git remote get-url origin`.
2. Preview: run [`scripts/kojo-setup.sh`](../scripts/kojo-setup.sh) `--dry-run --team <KEY>`. Tell the owner in two lines what will change.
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
| Labels | route, tier, flag, station, origin, three risk axes, `agent-authored`, `needs-owner`, `kojo:stop` |

Linear's GitHub integration is a workspace setting the script cannot flip. If the Linear connector is available, check that the team exists and say whether PR links appear.
