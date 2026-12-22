# Station security matrix (Rule of Two)

**Decision:** D-037 (Kojo v2.0.0), items #21 and #25 of the skills research. Referenced from `KOJO-RULES.md` and `guardrails.md`.
**Rule:** no single run may hold all three powers at once: **A** reads untrusted input, **B** touches private data, **C** writes or sends outside Kojo's own sandbox. A run that would hold all three splits into two runs, or stops at `needs-owner`. Source: Meta's "Agents Rule of Two" (2025) and the Skill-Inject study (arXiv 2602.20156).

## Definitions

- **A, untrusted input:** text Kojo did not write and the owner did not type: PR bodies, diffs, review and bot comments, issues, CI logs, web pages, screenshots, prod signals, customer text, worker reports.
- **B, private data:** credentials, customer records, production data or telemetry, and private business connectors (Slack, Gmail, internal data tools, PostHog, Granola). Repo source code on a Kojo branch is not B.
- **C, outside write or send:** any change beyond the card's own Linear posts, the card's own `kojo/` branch and its PR to `staging`: messages to people, new cards on other teams, shared settings, other repos, deploys, merges, web requests that carry data out (query strings, form posts).

## Matrix

| Station | A | B | C | Verdict | How the run is split or limited |
|---|---|---|---|---|---|
| Desk | yes | yes | yes | **all three: split** | Run 1 (read): classify the ask into a fixed-schema triage record, no write tools. Run 2 (act): create or label the card only from the record's fields, never from raw text. Anything outbound beyond Linear: `needs-owner`. |
| Inquiry | yes | yes | yes | **all three: split** | Web run: public sources only, no private connectors. Private run: connectors only, no web fetch. The brief merges both from the two outputs. |
| Watch | yes | yes | yes | **all three: split** | Signal run: summarize PostHog or log data into a redacted fixed-schema signal, no write tools. Desk files the card from that record (cap 3 proactive cards a day, `kojo-check.py cap`). |
| Spec | yes | no | no | two of three, ok | Writes only the card post and spec. |
| Maker | yes | no | no | two of three, ok | Own branch and PR only, guard hook on; preview DB only; reads the fixed-schema redacted brief, never raw customer text. |
| Critic | yes | no | no | ok | Verdict post only; fresh context. |
| Witness | yes | test identity | no | ok | Test identity stays in env, never in context or evidence; fresh context. |
| Sentinel | yes | when it finds secrets | no | ok | Never echoes a found secret: reports file:line and type only. |
| Recorder | yes | metrics | no | ok | Digest goes to the owner's card or doc only. |
| Foreman | yes | no | no | ok | Proposals only, through a PR to the Kojo repo the owner merges (cap 3 proactive cards a day). |
| Scribe | yes | no | no | ok | Docs PR to `staging` only. |

## Skill allowlist (Kojo-only, max 4 per station)

Desk pre-picks 1 to 3 of these per card (#21). A station never loads a skill off its list; non-Kojo skills stay hidden from station bots.

| Station | Kojo skills |
|---|---|
| Desk | `kojo-intake-triage`, `kojo-grill`, `kojo-merge-packet`, `kojo-handoff` |
| Spec | `kojo-spec-freeze`, `kojo-card-split`, `kojo-grill`, `kojo-design-system` |
| Maker | `kojo-build`, `kojo-diagnose`, `kojo-design-system`, `kojo-ui-craft` |
| Critic | `kojo-review`, `kojo-design-review`, `kojo-architecture-sweep` |
| Witness | `kojo-witness-proof`, `kojo-design-review`, `kojo-diagnose` |
| Sentinel | `kojo-review`, `kojo-fanout` |
| Inquiry | `kojo-inquiry`, `kojo-fanout` |
| Watch | `kojo-intake-triage`, `kojo-diagnose` |
| Recorder | `kojo-lessons`, `kojo-merge-packet`, `kojo-witness-proof`, `kojo-handoff` |
| Foreman | `kojo-lessons`, `kojo-architecture-sweep`, `kojo-fanout` |
| Scribe | `kojo-docs-pr`, `kojo-grill` |

`kojo-setup` is owner-only: it runs from `/kojo-init` and never self-triggers (`harness/*.yaml`).

## Tool allowlist

| Station | Allowed tools | Denied |
|---|---|---|
| Desk | Linear read and write (own team), GitHub read, Slack read, internal data read (read run only) | Slack or email send, GitHub write, installs |
| Spec | Linear post on the card, GitHub read, code search, `kojo-check.py hash` | GitHub write, connectors with customer data |
| Maker | git and `gh` on its own `kojo/` branch (guard hook on), package manager in the sandbox, preview DB | merges, tags, workflow edits, prod or staging DB, Slack, Linear from subagents |
| Critic | GitHub read, `gh pr checks`, `kojo-check.py`, Linear post on the card | git push, PR approve or merge |
| Witness | browser on the preview of one SHA, test identity, `kojo-check.py hash`, Linear post | source and diff reads, production URLs, real customer accounts |
| Sentinel | GitHub read, secret and dependency scanners, Linear labels on the card | git push, posting found secrets |
| Inquiry | web fetch (web run), read-only connectors (private run), own proto branch | both in one run, PRs from proto branches |
| Watch | PostHog read, Vercel deploy read, logs read | card creation (Desk files), any send |
| Recorder | Linear read, GitHub read, PostHog read, own digest doc | edits to cards it audits |
| Foreman | Linear read, GitHub read, Kojo repo PR branch | changes to installed skills or hooks without the owner's yes |
| Scribe | git and `gh` on its own docs branch, GitHub read | `CHANGELOG.md`, accepted ADRs, merges |

## Checks

Every station's harness file (`plugins/kojo-skills/harness/*.yaml`) must match the skill allowlist above; `kojo lint skills` fails on drift between `KOJO-RULES.md` menus and the harness files.
