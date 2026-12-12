# Worked example: audit a page header change

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical web app with light and dark themes; `@axe-core/cli` 4.14.1 from npm.

**Critic (diff):** `kojo-check.py tokens` found one line:
`components/projects/header.tsx:44  arbitrary-value text-[13px]  FIX: use the scale class from the design doc`. Bounce with that finding; round 2 is clean.

**Witness (preview of the head SHA, blind):**
| Cn | Check | Desktop light | Desktop dark | Mobile light | Mobile dark | Evidence |
|---|---|---|---|---|---|---|
| C1 | count badge text contrast | 5.2:1 PASS | 4.9:1 PASS | 5.2:1 PASS | 4.9:1 PASS | computed colors, screenshots |
| C1 | filter focus ring vs background | 3.4:1 PASS | 3.1:1 PASS | same | same | focus screenshots |
| C2 | keyboard order: title, filter, search, New project | PASS | PASS | PASS | PASS | Tab walk notes |
| C2 | names: New project button, search input | PASS | PASS | PASS | PASS | axe 0 violations per mode |

**Visual diff:** only the header changed; it maps to C1 and C2.
**What did not run:** screen reader pass (no macOS runner in the harness).
