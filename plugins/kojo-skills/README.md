# kojo-skills

Everything an agent needs to work the Kojo way, in one install. Kojo turns an ask into a reviewed PR on staging. A person merges. Nothing ships by itself.

## What you get

| Part | Count | What it does |
|---|---|---|
| Skills | 19 | One per job on the belt, listed below |
| Rules | 4 | Always-on Kojo rules, plain-language rule, engineering principles, migration safety (on SQL files) |
| Agents | 8 | Subagents for Spec, Maker, Critic (two axes), Witness, Sentinel, Inquiry, plus an optional adversary |
| Commands | 4 | `/kojo-init`, `/kojo-ask`, `/kojo-intake`, `/kojo-packet` |
| Hook | 1 | Blocks `gh pr merge`, auto-merge, pushes or deletes on main or staging, plain and `+refspec` force pushes, tags, releases, shared-environment migrations |
| Gates | 1 | `scripts/kojo-check.py`: deterministic exit codes for branch name, freshness (G1), slice size (G9), tier:0 (G7), spec and contract hashes (G8), failure dedup (G3), readiness (G1), PR shepherd (G2), PR body parts (G8, G11, D-036) |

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
| `kojo-ui-quality` | Maker, Critic, Witness, Spec | A card changes the UI |
| `kojo-witness-proof` | Witness, Recorder | Proving each criterion on the preview |
| `kojo-merge-packet` | Desk, Recorder | All criteria PASS and the owner must decide |
| `kojo-architecture-sweep` | Foreman (Critic, Spec) | Finding where the code is hard to change or test |
| `kojo-handoff` | All stations | Passing work on, resuming, pausing, or a long unattended run |
| `kojo-principles` | Maker, Critic, Spec | Shared engineering principles, plus a TypeScript checklist |
| `kojo-fanout` | All stations | Running parallel subagents with one trustworthy report |
| `kojo-lessons` | Foreman, Recorder | The same mistake twice: fix it with types, lints and tests, not prose |
| `kojo-writing` | Scribe, Desk, Maker | PR bodies, docs, posts and plain-language rewrites |
| `kojo-docs-pr` | Scribe | A PR merged and the docs PR must log its decisions (ADR, guide, Decisions logged table) |

Every skill has the same shape: a third-person trigger with a "Do not use" boundary, a Contract (Inputs, Output, Invariants, Terminal states `PASS` or `needs-mukul`), Steps, runnable Checks, Failure modes and Never. `scripts/lint_skills.py` at the repo root enforces it.

## Deterministic gates

Skills call `python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" <gate>`. Set `KOJO_PLUGIN_ROOT` to this plugin's folder (Claude Code also exposes it as `${CLAUDE_PLUGIN_ROOT}`). Every gate is read-only (only `failsig --record` appends to its local state file) and treats unknown as a fail.

| Gate | Exit codes |
|---|---|
| `branch-name NAME [--key KEY]` | 0 valid, 1 invalid |
| `fresh [--base staging]` | 0 contains latest base, 10 stale |
| `slice-size [--cap 1000]` | 0 under, 12 over (lockfiles and generated files excluded) |
| `tier0` | 0 all six confirmed, 13 not tier:0 (including unknown) |
| `hash spec\|contract FILE` | prints `sha256:...` |
| `failsig ... [--state F] [--record]` | 0 new, 20 already sent |
| `ready --pr N --sha S --critic-sha S --witness-sha S [--flagged --sentinel-sha S]` | 0 ready, 1 not ready, 3 unknown |
| `watch --pr N` | 0 green, 2 review, 3 checks failed or none, 4 head moved, 5 conflict, 6 timeout, 7 closed |
| `pr-body FILE [--docs]` | 0 ok, 14 missing parts |

Tests: `python3 -m unittest discover -s scripts/tests -p 'test_*.py'` and `bash scripts/tests/test-kojo-guard.sh`.

## Install

See the root [README](../../README.md). In short:

- **Claude Code:** `/plugin marketplace add mukulchugh/kojo`, then `/plugin install kojo-skills@kojo`.
- **Cursor (Teams and Enterprise):** Dashboard, Plugins and MCPs, New marketplace, Import from a repository, paste `https://github.com/mukulchugh/kojo`, then install `kojo-skills` from Customize.

Then, in a fresh repo, run `/kojo-init` once.

## Layout

```
kojo-skills/
  .cursor-plugin/plugin.json    Cursor manifest
  .claude-plugin/plugin.json    Claude Code manifest
  skills/<slug>/SKILL.md        19 skills (kojo-setup also has scripts/, kojo-spec-freeze has templates/, kojo-principles has references/)
  rules/*.mdc                   always-on rules (Cursor)
  agents/*.md                   subagents
  commands/*.md                 slash commands
  cursor-hooks/hooks.json       guard hook (Cursor format)
  hooks/hooks.json              guard hook (Claude Code format)
  scripts/kojo-guard.sh         the guard both hooks call
  scripts/kojo-check.py         deterministic gates with exit codes
  scripts/tests/                guard, gate and setup tests
  licenses/, NOTICE.md          third-party credits
```

Claude Code does not read `rules/`. For Claude, `kojo-setup` writes the same rules into the repo's `AGENTS.md` and `CLAUDE.md`.

## Credits

Adapted from Matt Pocock's skills (MIT), pstack by Lauren Tan (MIT) and Impeccable by Paul Bakaus (Apache-2.0). See [NOTICE.md](NOTICE.md).
