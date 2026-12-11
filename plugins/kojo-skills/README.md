# kojo-skills

Everything an agent needs to work the Kojo way, in one install. Kojo turns an ask into a reviewed PR on staging. A person merges. Nothing ships by itself.

## What you get

| Part | Count | What it does |
|---|---|---|
| Skills | 19 | One per job on the belt, listed below |
| Rules | 4 | Always-on Kojo rules, plain-language rule, engineering principles, migration safety (on SQL files) |
| Agents | 8 | Subagents for Spec, Maker, Critic (two axes), Witness, Sentinel, Inquiry, plus an optional adversary |
| Commands | 4 | `/kojo-init`, `/kojo-ask`, `/kojo-intake`, `/kojo-packet` |
| Hook | 1 | Blocks `gh pr merge`, pushes to main or staging, plain force pushes, tags, releases, shared-environment migrations |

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
  licenses/, NOTICE.md          third-party credits
```

Claude Code does not read `rules/`. For Claude, `kojo-setup` writes the same rules into the repo's `AGENTS.md` and `CLAUDE.md`.

## Credits

Adapted from Matt Pocock's skills (MIT), pstack by Lauren Tan (MIT) and Impeccable by Paul Bakaus (Apache-2.0). See [NOTICE.md](NOTICE.md).
