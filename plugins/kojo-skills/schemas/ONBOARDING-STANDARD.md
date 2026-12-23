# Kojo Onboarding Standard v1.1.0

**One file. One schema. Any repo.** Every Kojo skill reads `kojo.json` at the repo root instead of guessing. Unknown stays `null`, never guessed.

Schema: `kojo.schema.json` (JSON Schema 2020-12). The ratchet baseline lives inside the same file at `ratchet.baseline`. Validator: `kojo config` in the `kojo` CLI; the plugin's `scripts/kojo-check.py config` runs the same checks where the CLI is not installed. `schemaVersion` 1.1.0 adds optional design allowlists; 1.0.0 files stay valid.

## 1. Rules that never change

| # | Invariant | Enforced by |
|---|---|---|
| 1 | `repo.allowAutoMerge` is always `false` | schema const, validator ERROR |
| 2 | `repo.maxSliceLines` is at most 1000, `repo.maxWipPrs` at most 5 | schema maximum. Repos may tighten, never loosen |
| 3 | `kojo.json` is in `boundaries.protectedPaths` and `boundaries.tier0BlockedPaths` | schema contains. No agent edits its own config or ratchet baseline |
| 4 | Unknown keys fail | `additionalProperties: false` on every fixed object |
| 5 | A gate command never pushes, merges, tags, forces, or skips hooks | validator command check |
| 6 | No secret values anywhere. Env var NAMES only | validator secret scan |
| 7 | `null` command means "unavailable", and the run reports it under **What did not run** | skills |
| 8 | Station overrides only add skills and checks | schema (no weakening keys exist) |
| 9 | Tier 0 needs: every file in `tier0EligiblePaths` and none in `tier0BlockedPaths`. Blocked wins | validator overlap check, `kojo check tier0` |

## 2. Repo layout

```text
kojo.json                  # required. The only Kojo file. Config + ratchet baseline. Validated against kojo.schema.json
AGENTS.md                  # required. Root guide, wins when docs disagree
DESIGN.md                  # UI repos only (docs.designGuide, else null)
quality.md                 # optional quality log (docs.qualityFile, else null)
docs/decisions/
  README.md                # decision index
  platform-limits.md       # one line per platform limit, append only
  NNNN-slug.md             # one file per hard-to-reverse decision
```

Every path above is a **default**. Any of them can be remapped in `docs.*`. See section 6.

## 3. Config sections (read this, skip the rest)

| Section | Answers | Key fields |
|---|---|---|
| `repo` | Who, where, how big | `name` `defaultBaseBranch` `branchPrefix` `issueKeyPattern` `ownerHandle` `maxWipPrs` `maxSliceLines` `requireRebaseOnBase` `allowAutoMerge` `stack` |
| `docs` | Where truth lives | `agentsGuide` `designGuide` `decisionsDir` `decisionsIndex` `platformLimits` `qualityFile` `proceduresDir` `prTemplate` `guideBudgetCommand` `docBudgets` |
| `context` | Which files hold the rules | `sources[]` with `path` `required` `tracksPaths`. See section 7 |
| `commands` | What to run per gate | `install` `typecheck` `lint` `unitTest` `integrationTest` `e2eTest` `a11yTest` `build` `designTokenCheck` `deadCodeCheck` (all required, string or `null`) |
| `boundaries` | What is off limits or risky | `protectedPaths` `riskPaths{blast,complexity,damage,sentinel}` `tier0EligiblePaths` `tier0BlockedPaths` `primitiveDirs` `forbiddenPatterns` |
| `design` | UI bar | `tokenSourcePaths` `componentLibraryPaths` `wcagLevel` `viewports` `themes` `allowArbitraryColors` `motionReducedCheck` `allowedArbitraryValues` `allowedColors` `warnPatterns` |
| `preview` | Where proof runs | `provider` `urlPattern` `bypassHeaderEnvVar` (a NAME) `smokePaths` `healthEndpoint` |
| `ratchet` | What may never get worse | `blockNewSkips` `blockNewSuppressions` `blockDeletedTests` `trackedMetrics` `baseline` (`null` until captured, then `capturedAt` `commitSha` `counts` `metrics`) |
| `signals` | Proactive work | `proactiveDailyCardCap` `readOnlySources` |
| `stationOverrides` | Optional per station adds | `extraSkills` (max 3) `extraChecks` |

Stacks: `commands` are plain strings, so TS/JS, Python, Go, Rust, JVM and monorepos all fit. Example: `"go test ./..."`, `"cargo clippy -- -D warnings"`, `"uv run pytest"`, `"nx run-many -t lint"`.

## 4. Which skill reads what

| Skill | Config fields read |
|---|---|
| `kojo-setup` | writes everything: `repo.stack`, `commands.*`, `docs.*`, `ratchet.*` |
| `kojo-intake-triage` | `repo.issueKeyPattern`, `repo.maxWipPrs`, `signals.proactiveDailyCardCap`, `boundaries.riskPaths`, `boundaries.tier0*` |
| `kojo-grill` | `docs.agentsGuide`, `docs.decisionsDir`, `docs.platformLimits` |
| `kojo-spec-freeze` | `repo.issueKeyPattern`, `repo.maxSliceLines`, `boundaries.protectedPaths`, `docs.decisionsIndex` |
| `kojo-card-split` | `repo.maxSliceLines`, `repo.maxWipPrs`, `repo.stack.workspaceGlobs` |
| `kojo-architecture-sweep` | `boundaries.primitiveDirs`, `docs.decisionsDir`, `commands.deadCodeCheck`, `docs.agentsGuide` |
| `kojo-inquiry` | `signals.readOnlySources`, `docs.agentsGuide`, `docs.decisionsIndex` |
| `kojo-fanout` | `repo.maxWipPrs`, `repo.branchPrefix`, `stationOverrides` |
| `kojo-build` | `repo.defaultBaseBranch`, `repo.branchPrefix`, `repo.requireRebaseOnBase`, `repo.maxSliceLines`, `commands.install/typecheck/lint/unitTest/build`, `boundaries.primitiveDirs/protectedPaths/forbiddenPatterns`, `ratchet.*` |
| `kojo-review` | `boundaries.*`, `ratchet.*`, `commands.typecheck/lint/unitTest/deadCodeCheck`, `docs.decisionsDir` |
| `kojo-witness-proof` | `preview.*`, `commands.integrationTest/e2eTest/a11yTest`, `design.viewports/themes` |
| `kojo-diagnose` | `commands.unitTest/integrationTest/e2eTest`, `ratchet.trackedMetrics` |
| `kojo-design-system` | `docs.designGuide`, `design.tokenSourcePaths/componentLibraryPaths/allowArbitraryColors/allowedArbitraryValues/allowedColors/warnPatterns`, `boundaries.forbiddenPatterns`, `commands.designTokenCheck` |
| `kojo-ui-craft` | `docs.designGuide`, `design.componentLibraryPaths/themes/viewports/motionReducedCheck`, `boundaries.primitiveDirs` |
| `kojo-design-review` | `design.*`, `commands.a11yTest/designTokenCheck`, `preview.*` |
| `kojo-docs-pr` | `docs.*` (all), `docs.guideBudgetCommand`, `docs.docBudgets` |
| `kojo-merge-packet` | `repo.ownerHandle`, `repo.defaultBaseBranch`, `docs.prTemplate`, `ratchet.baseline`, `preview.urlPattern` |
| `kojo-handoff` | `repo.ownerHandle`, `repo.branchPrefix`, `repo.issueKeyPattern`, `stationOverrides` |
| `kojo-lessons` | `docs.agentsGuide`, `docs.qualityFile`, `docs.decisionsDir` |

**Rule for every skill:** read `kojo.json` first. If it is missing or invalid, stop at **needs-owner** with the validator's `FIX:` lines. Never fall back to guessed values.

## 5. Onboard any repo in 3 steps

| Step | Command | What it does | Writes |
|---|---|---|---|
| 1 | `kojo-setup.sh --init` | Detects stack and fills a starter config | `kojo.json` only if absent. Otherwise writes nothing and prints a proposed diff |
| 2 | `kojo config` | Validates schema, invariants, and that every declared path exists | nothing |
| 3 | `kojo-setup.sh --baseline` | Counts skipped tests, suppressions, a11y and guide-budget violations on the base branch tip | only `ratchet.baseline` inside `kojo.json` |

**Step 1 detection** (first match wins, nothing found means `null`):

| Signal | Detected |
|---|---|
| `package.json` plus lockfile | languages, `packageManager`, scripts mapped to `typecheck` `lint` `unitTest` `build` |
| `pyproject.toml` / `requirements.txt` | python, `uv` / `pip`, `pytest`, `ruff`, `mypy` if configured |
| `go.mod` | `go build ./...`, `go vet ./...`, `go test ./...` |
| `Cargo.toml` | `cargo build`, `cargo clippy`, `cargo test` |
| `pnpm-workspace.yaml`, `nx.json`, `turbo.json`, workspaces in `package.json` | `repo.stack.monorepo = true`, `workspaceGlobs` |
| `playwright.config.*` | `commands.e2eTest` |
| `vercel.json`, `netlify.toml`, `fly.toml`, `Dockerfile` | `preview.provider` candidate (confirm, never silent) |
| `AGENTS.md`, `DESIGN.md`, `docs/decisions/`, PR template | `docs.*` mapped to what exists |
| default branch from the remote | `repo.defaultBaseBranch` |

**Step 1 never:** overwrites a file, moves a file, runs an install, or invents a command. Missing docs are proposed as stubs in the setup PR, not created silently.

**Step 2 prints** one `ERROR path: message` line and one exact `FIX:` line per problem. Exit 0 valid, 1 invalid, 2 unreadable.

**Step 3 rule:** counts may fall, never rise. `ratchet.trackedMetrics` must all exist in `ratchet.baseline`. Refreshing the baseline is an owner-approved PR, never an agent edit. Custom metrics set `direction`: `max` (current at most baseline) or `min` (current at least baseline).

**Done when:** `kojo config --repo-root .` exits 0 (it fails while `ratchet.baseline` is still `null`) and one dry-run card passes.

## 6. Mature repos: map, do not move

A repo that already has docs keeps every file where it is. Point the config at them.

| Repo already has | Set |
|---|---|
| Guide at a custom path | `docs.agentsGuide` |
| Decisions in another folder | `docs.decisionsDir`, `docs.decisionsIndex` |
| No limits file or no quality log | `docs.platformLimits: null`, `docs.qualityFile: null` |
| Procedures in a hidden folder | `docs.proceduresDir` |
| Guide size test already in CI | `docs.guideBudgetCommand` plus `docs.docBudgets` |
| Own PR template | `docs.prTemplate` |
| Migrations, auth, billing dirs | `boundaries.protectedPaths`, `tier0BlockedPaths`, `riskPaths.damage`, `riskPaths.sentinel` |
| Shared UI library | `boundaries.primitiveDirs`, `design.componentLibraryPaths` |

Worked example for a real mature monorepo (zero file moves): the mapped config in `examples/` (not the starter). Generic starter: `starter.kojo.json` (in the plugin's `schemas/`, or `examples/` in the standalone pack).

## 7. List the rules an agent must read

`context.sources[]` points at instruction files. It never holds rule text. It replaces the paths in `docs`, which still work for now.

```json
"context": {
  "sources": [
    { "path": "docs/api.md", "required": true, "tracksPaths": ["src/api/**"] }
  ]
}
```

| Field | Meaning |
|---|---|
| `path` | One file or one folder in this repo |
| `required` | `true`: a branch that deletes, blanks or unlists it fails. So does one that leaves only imports that end at no file |
| `tracksPaths` | Globs of the code the doc describes |

`kojo context compile [--base <ref>] [--json]` prints one `SOURCE` line per file, with its SHA, and one `DIGEST`. It adds the instruction files the repo already has. The list comes from the merge-base, so a branch cannot change it. It reads commits only, never the working tree.

Copies of one file, links to it and stubs that only import it (one line, `@<path>`) share one line that ends with `aliases=<a,b>`.

| Exit code | Meaning |
|---|---|
| 0 | Pass, with or without warnings |
| 1 | A pointer names a missing file, or a required doc was dropped |
| 3 | Unknown: no trusted base or an unreadable config. Never a pass |

| Warning | Printed when | Fix |
|---|---|---|
| `context-stale` | A `tracksPaths` file changed on the branch and the doc did not | Update the doc, or narrow `tracksPaths` |
| `context-dupes` | Two files share a paragraph of 200 or more characters. At most 100 pairs are printed, and files over 5 MiB are skipped | Keep it in one file and point to it from the other |

## 8. Validate

```bash
kojo config                     # kojo.json at the repo root: schema + invariants
kojo config --repo-root .       # plus every declared path + captured baseline
kojo config --print-effective   # config with schema defaults filled in
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" config --repo-root .   # plugin fallback without the CLI, same checks
```

Output shape:

```text
ERROR $.repo.allowAutoMerge: INVARIANT violated: must be false. Kojo never merges. A human merges every PR.
FIX: set $.repo.allowAutoMerge to false
FAIL: 1 error(s), 0 warning(s)
```

## 9. Change rules

- `schemaVersion` changes only with a migration note and a new validator test.
- New optional fields are minor. Renames or removals are major.
- Only the owner edits `kojo.json`. Agents propose changes in a PR, never in place.
- One file only: no Kojo folder, no separate baseline or schema files.
- This file and `kojo.schema.json` stay repo-agnostic. Repo names live only in `examples/`.
