# Kojo Setup: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. Confirm the repo: `git rev-parse --show-toplevel` and `git remote get-url origin`.
2. Preview: run [`scripts/kojo-setup.sh`](../scripts/kojo-setup.sh) `--dry-run --team <KEY>`. Tell the owner in two lines what will change.
3. Apply: same command without `--dry-run`. Add `--base <branch>` or `--owner <login>` only when they differ from the detected values.
   - `--init` alone writes only `kojo.json`: detected from `package.json`, `pyproject.toml`, `go.mod`, `Cargo.toml`, the git default branch, `AGENTS.md`, `DESIGN.md`, `docs/decisions/`, token files and migration folders. If `kojo.json` exists it is never overwritten; the script prints the proposed diff for an owner PR.
   - Validate: `kojo config --repo-root .` prints one `ERROR` and one exact `FIX:` per problem.
   - `--baseline` (owner-approved, on the base branch tip) writes real counts into `ratchet.baseline` and nothing else. `--no-run` skips running `commands.a11yTest` and `docs.guideBudgetCommand` and records 0 with a note.
4. Add `--protect` only when the owner asked for branch protection. It needs admin rights and may need a paid plan.
5. Rerun once. The second run must change nothing (idempotence proof).

## What it writes

| Step | Result |
|---|---|
| Config | `kojo.json` at the repo root (the only Kojo file, schema `schemas/kojo.schema.json`): `repo` (base, `issueKeyPattern` from `--team`, owner, WIP 5, slice 1,000, `allowAutoMerge: false`), `docs`, `commands`, `boundaries`, `design`, `preview`, `ratchet`, `signals`. Old `.kojo/` files are reported, never deleted |
| Agent rules | Marked Kojo block in `AGENTS.md` and `CLAUDE.md`, replaced in place on rerun |
| PR template | `.github/pull_request_template.md` only if the repo has none |
| Base branch | Creates `staging` from the default branch if missing (the default base) |
| Labels | route, tier, flag, station, origin, three risk axes, `agent-authored`, `needs-owner`, `kojo:stop` |

The tracker's repo-host integration (for example Linear's GitHub integration) is a workspace setting the script cannot flip. If a tracker connector is available, check that the team exists and say whether PR links appear.

`kojo init` is the CLI path for `kojo.json`: it asks up to 9 questions (or lists them with `--json` so an agent asks in chat), checks the app repo and tracker are reachable, and fills the adapter slots. Queue, tracker and edge secrets never go in `kojo.json`; they live only in the edge host's env vars.

## Pre-warmed cloud sandbox snapshots and caches

For sub-hour Maker runs, configure a pre-warmed cloud sandbox snapshot with dependencies, toolchains and build/dependency cache reuse baked in (never secrets). Refresh the warm snapshot whenever lockfiles (`package-lock.json`, `bun.lock`, `Cargo.lock`, `uv.lock`) or runtime toolchain versions change, with the owner's approval.
