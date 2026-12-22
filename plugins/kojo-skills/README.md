# kojo-skills

Everything an agent needs to work the Kojo way, in one install. Kojo turns an ask into a reviewed PR on the base branch (`repo.defaultBaseBranch` in `kojo.json`). A person merges. Nothing ships by itself.

## What you get

| Part | Count | What it does |
|---|---|---|
| Skills | 19 | One per job on the belt, listed below |
| Rules | 2 | `KOJO-RULES.md` (always on, under 8 KB: hard rules, G1 to G12, v2 rules, Rule of Two, station menus, writing, engineering) and migration safety on SQL files |
| Agents | 8 | Subagents for Spec, Maker, Critic (two axes), Witness, Sentinel, Inquiry, plus an optional adversary |
| Commands | 4 | `/kojo-init`, `/kojo-ask`, `/kojo-intake`, `/kojo-packet` |
| Hook | 1 | Self-checks its SHA-256 pin, blocks shell or Write/Edit changes to workflows, hooks, the guard, KOJO-RULES.md and skills.lock.json, asks the owner before any write to `kojo.json` or a `--baseline` refresh, blocks trusting a repo's own git hooks, MCP servers or .env, and blocks `gh pr merge`, auto-merge, pushes or deletes on main or staging, plain and `+refspec` force pushes, tags, releases, shared-environment migrations |
| Gates | 1 | `kojo check` and `kojo config` in the CLI, plus `scripts/kojo-check.py` for watch, flaky, dryrun and unused: deterministic exit codes for branch name, freshness (G1), slice size (G9), tier:0 (G7), spec and contract hashes (G8), failure dedup (G3), readiness (G1), PR shepherd (G2), PR body parts (G8, G11, D-036), and v2 gates: ratchet, scope, flaky, cap, dryrun, unused, tokens, config. Repo settings come from `kojo.json`. Every failure prints a `FIX:` line |
| Schema | 1 | `schemas/kojo.schema.json`: the one repo file, `kojo.json` at the repo root (config plus ratchet baseline), with `starter.kojo.json` and `ONBOARDING-STANDARD.md` |
| Harness | 3 | `harness/claude.yaml`, `codex.yaml`, `grok.yaml`: per-skill tools, invocation and fresh context, kept out of SKILL.md |
| Installer | 1 | `kojo install` (Rust CLI): installs by pinned hash (`skills.lock.json`) into `~/.agents/skills`; `--verify` checks the lock, `--write-lock` re-pins (owner only) |

## Skills by station

Belt: Desk, Spec, Maker, Critic (plus Sentinel on flags), Witness, merge packet, Recorder. Foreman improves Kojo. Scribe keeps docs true. Watch reads production signals.

| Skill | Station | Use it when |
|---|---|---|
| `kojo-setup` | Desk | A fresh repo needs Kojo set up, in one run |
| `kojo-intake-triage` | Desk, Watch | A new ask or alert needs route, tier, flags |
| `kojo-grill` | Desk, Spec, Scribe | An ask is vague or terms clash |
| `kojo-spec-freeze` | Spec | A card needs a frozen spec with numbered criteria |
| `kojo-card-split` | Spec, Desk | A spec is too big for one lane |
| `kojo-build` | Maker | Building a frozen spec, including conflicts and rebases |
| `kojo-diagnose` | Maker, Watch, Witness | A bug or regression needs a feedback loop first |
| `kojo-inquiry` | Inquiry (Spec, Maker) | Facts or a throwaway prototype are needed before a spec |
| `kojo-review` | Critic, Sentinel | Reviewing a PR SHA, plus the security pass on flagged cards |
| `kojo-design-system` | Spec, Maker | Picking tokens, primitives, motion and dark mode for a UI card from `DESIGN.md` |
| `kojo-ui-craft` | Maker, Spec | Building a UI change with every state, motion, a11y and responsive craft |
| `kojo-design-review` | Critic, Witness | Reviewing or proving a UI diff: tokens, WCAG AA, light and dark, desktop and mobile |
| `kojo-witness-proof` | Witness, Recorder | Proving each criterion on the preview |
| `kojo-merge-packet` | Desk, Recorder | All criteria PASS and the owner must decide |
| `kojo-architecture-sweep` | Foreman (Critic, Spec) | Finding where the code is hard to change or test |
| `kojo-handoff` | All stations | Passing work on, resuming, pausing, or a long unattended run |
| `kojo-fanout` | All stations | Running parallel subagents with one trustworthy report |
| `kojo-lessons` | Foreman, Recorder | The same mistake twice: fix it with types, lints and tests, not prose |
| `kojo-docs-pr` | Scribe | A PR merged and the docs PR must log its decisions (ADR, guide, Decisions logged table) |

Every skill (v2.2.0) is at most 80 lines with pure agentskills.io frontmatter (name, description, metadata): a Contract, an Impossible card stop, an Untrusted input rule, a decision table, runnable Checks, a Report that ends with "What did not run", Failure modes, Never, a Feedback line to `kojo-lessons`, and `references/` one level deep with a worked example. The engineering table and writing standard moved to `docs/principles.md` and `docs/writing.md`. Station menus and the Rule of Two live in `rules/KOJO-RULES.md`. `kojo lint skills` (Rust CLI) enforces all of it; `evals/` holds the trigger, injection and behavioral suites.

## Deterministic gates

Skills call the `kojo` CLI: `kojo check <gate>` and `kojo config`. Four gates are not ported yet and stay in the plugin script, `python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" watch|flaky|dryrun|unused`, with the `detect` and `counts` helpers behind `kojo-setup.sh`. Set `KOJO_PLUGIN_ROOT` to this plugin's folder (Claude Code also exposes it as `${CLAUDE_PLUGIN_ROOT}`). The table lists every gate; the script still answers the ported ones with the same exit codes. Every gate is read-only (only `failsig --record` appends to its local state file) and treats unknown as a fail. Repo gates read `kojo.json` at the repo root; when it is missing they fail with `FIX: run kojo-setup.sh --init`. `--base` defaults to `origin/<repo.defaultBaseBranch>`; `kojo check` reads that from the `kojo.json` committed on the base (found through `origin/staging`), so pass `--base` on a repo without a `staging` branch.

| Gate | Exit codes |
|---|---|
| `config [PATH] [--repo-root DIR] [--print-effective]` | 0 valid, 1 invalid, 2 unreadable; `ERROR` plus exact `FIX:` per problem |
| `branch-name NAME [--key KEY]` | 0 valid, 1 invalid (key defaults to `repo.issueKeyPattern`) |
| `fresh [--base BRANCH]` | 0 contains latest base, 10 stale |
| `slice-size [--cap 1000]` | 0 under, 12 over (lockfiles and generated files excluded) |
| `tier0` | 0 all six confirmed, 13 not tier:0 (including unknown) |
| `hash spec\|contract FILE` | prints `sha256:...` |
| `failsig ... [--state F] [--record]` | 0 new, 20 already sent |
| `ready --pr N --sha S --verdicts F [--flagged]` (`kojo check ready`: the Maker verdict (`actor.station` `"maker"`, its `session` and `modelFamily`), plus PASS verdicts on the head SHA from Critic, Witness and, when flagged, Sentinel; the plugin script's older form takes `--critic-sha`, `--witness-sha`, `--sentinel-sha`) | 0 ready, 1 not ready, 3 unknown |
| `watch --pr N` | 0 green, 2 review, 3 checks failed or none, 4 head moved, 5 conflict, 6 timeout, 7 closed |
| `pr-body FILE [--docs]` | 0 ok, 14 missing parts |
| `ratchet` | 0 clean, 21 new skip, ignore, lint disable, deleted test, lowered threshold, or a count above `ratchet.baseline` |
| `scope --spec F` | 0 inside allowed paths, 15 drift, `boundaries.protectedPaths` touched, or unknown |
| `flaky --runs 20 -- CMD` | 0 stable, 22 prints the fail rate |
| `cap --station S --state F` | 0 under `signals.proactiveDailyCardCap` today, 16 at cap |
| `dryrun --state F` | 0 last 5 manual cards clean, 17 hold the relay |
| `unused --log F` | 0 all used, 18 retirement proposals, 3 unknown |
| `tokens` | 0 clean, 19 raw colors, `boundaries.forbiddenPatterns` hits or undocumented arbitrary values |
| `detect` / `counts` | read-only helpers behind `kojo-setup.sh --init` and `--baseline` |

Tests: `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` and `bash scripts/tests/test-kojo-guard.sh`. Evals: `python3 scripts/test_triggers.py`. Guard pin: `bash scripts/kojo-guard.sh --verify`. Lock: `kojo install --verify`. Lint: `kojo validate` and `kojo lint skills` (shellcheck required).

## Install

See the root [README](../../README.md). In short:

- **Claude Code:** `/plugin marketplace add <github-owner>/kojo` (the repo that hosts this plugin), then `/plugin install kojo-skills@kojo`.
- **Cursor (Teams and Enterprise):** Dashboard, Plugins and MCPs, New marketplace, Import from a repository, paste the Kojo repo URL, then install `kojo-skills` from Customize.

Then, in a fresh repo, run `/kojo-init` once. Other harnesses (Codex, Grok): `kojo install --harness codex` installs by pinned hash into `~/.agents/skills`.

## Layout

```
kojo-skills/
  .cursor-plugin/plugin.json    Cursor manifest
  .claude-plugin/plugin.json    Claude Code manifest
  skills/<slug>/SKILL.md        19 skills, each with references/ (worked-example.md); kojo-setup has scripts/, kojo-spec-freeze has templates/
  rules/KOJO-RULES.md           always-on rules (Cursor), plus kojo-migrations.mdc on SQL files
  docs/                         principles.md and writing.md (read on demand)
  harness/*.yaml                per-harness controls (claude, codex, grok)
  skills.lock.json              SHA-256 pin per skill folder
  agents/*.md                   subagents
  commands/*.md                 slash commands
  cursor-hooks/hooks.json       kojo guard before, kojo guard --post after (Cursor format)
  hooks/hooks.json              kojo guard before, kojo guard --post after (Claude Code format)
  hooks/run-guard.sh            runs kojo guard; without the CLI, passes unmanaged repos, refuses kojo.json repos
  scripts/kojo-guard.sh         the older shell guard (+ kojo-guard.sh.sha256 pin); the hooks now call the kojo binary
  scripts/kojo-check.py         deterministic gates with exit codes
  scripts/kojo_config.py        kojo.json validator behind kojo config (stdlib only)
  schemas/                      kojo.schema.json, starter.kojo.json, ONBOARDING-STANDARD.md
  scripts/test_triggers.py      validates and scores the eval suites
  scripts/tests/                guard, gate, config and setup tests (installer tests live in the Rust crates)
  evals/                        380 trigger queries, 54 injection cases, behavioral recipes (pass^k)
  licenses/, NOTICE.md          third-party credits
```

Claude Code does not read `rules/`. For Claude, `kojo-setup` writes `KOJO-RULES.md` into the repo's `AGENTS.md` and `CLAUDE.md`.

## Credits

Adapted from Matt Pocock's skills (MIT), pstack by Lauren Tan (MIT) and Impeccable by Paul Bakaus (Apache-2.0). See [NOTICE.md](NOTICE.md).
