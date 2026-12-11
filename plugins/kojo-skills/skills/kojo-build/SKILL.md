---
name: kojo-build
description: "Builds a frozen Kojo spec as Maker: branch lease from the latest origin/staging, primitives first, test-first at the named seams, a PR to staging with pasted proving output and a Before/After table, a SHA-bound shepherd with exit codes and fix caps, and conflict resolution by intent. Use when a card carries station:maker, or a Maker PR gets review, CI or conflict feedback. Do not use without a frozen spec (use kojo-spec-freeze), when the bug cause is unknown (kojo-diagnose first), or to merge anything."
---

# Kojo Build

Station: Maker.
Credit: adapted from mattpocock/skills `implement`, `tdd` and `resolving-merge-conflicts` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `architect`, `tdd`, and the `feature`, `refactoring` and `opening-a-pr` playbooks plus `worker.md` of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** a frozen spec with both hashes, allowed paths, seams, proving commands and the reuse list; `.kojo/kojo.json`.
- **Output:** one ready-for-review PR into `staging` from `kojo/<KEY>-<id>-<slug>`, plus a card post: PR link, base SHA, head SHA, tests run, what was not tested, blast radius, primitive search run.
- **Invariants:** branch from the latest `origin/staging`; stay inside allowed paths; reuse before new (G6); each slice under about 1,000 lines (G9); pasted proving output and Before/After table (G8); `agent-authored` label and "Written by Kojo (Maker)" footer (G11); never merge, never enable auto-merge; migrations only on the PR's preview or branch database.
- **Terminal states:** `PASS` (shepherd exit 0 on the head SHA, `station:critic` set) or a `needs-mukul` note at a cap (3 review rounds or 3 `[ci-fix]` commits) with what failed, the tries and the links.

## 1. Take the lease

`git fetch origin && git switch -c kojo/<KEY>-<id>-<slug> origin/staging`. Post branch, base SHA, runner id, model and vendor on the card: that post is the lease. One runner per branch; it expires after 2 hours without a progress post.

## 2. Before you write

- Load `kojo-principles`. Name the data shape first; sketch types and signatures when crossing a function boundary.
- **Primitives first (G6):** reuse or extend everything in the spec's reuse list. Before any new helper, component, query or pattern, run a live search. Each net-new primitive gets a one-line reason in the PR body.
- **Refactor cards:** pin behavior with a characterization test first (typecheck is not a pin), subtract, reshape in small green steps, migrate every caller in the same wave.
- **Bug cards:** the failing check lands before the fix in history.

## 3. Build test-first, in vertical slices

- Red, one minimal change, green, repeat. Only at the spec's seams; no seam means bounce to Spec.
- Expected values come from the spec, never from the code under test.
- Need a path outside allowed paths: ask Spec for an amendment. Slice past the cap: ask for a split.

## 4. Open and shepherd the PR (G2, G3)

- PR body: the 40-line format in `kojo-writing`, the Before/After table (Criterion, Before, After, Proof) and each proving command's real output.
- Run the shepherd bound to the head SHA and branch on its exit code:

| Exit | Meaning | Next |
|---|---|---|
| 0 | all checks green on the SHA | post, swap to `station:critic`; never merge |
| 2 | new review feedback | fix; counts toward 3 review rounds |
| 3 | checks failed, or none after 120s | fix if the failure signature is new; counts toward 3 `[ci-fix]` commits |
| 4 | head SHA changed | restart every gate on the new SHA |
| 5 | merge conflict | step 5 |
| 6, 7 | still pending at timeout, or PR closed | `needs-mukul` note |

## 5. Conflicts and rebases

Find the primary source for both sides (commits, PRs, cards) and resolve by intent; keep both intents when possible. Run typecheck, tests and format, then `git push --force-with-lease` on your own branch only. Unclear intent: post BLOCKED with the question.

## Checks

```bash
KC="python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py"
$KC branch-name "$(git branch --show-current)" --key "$(jq -r .linearTeam .kojo/kojo.json)"
$KC fresh --base staging          # 0 fresh, 10 stale: rebase first
$KC slice-size                    # 0 under cap, 12 over: ask Spec to split
$KC pr-body pr-body.md            # 0 ok, 14 missing table, output or footer
$KC watch --pr <n>                # exit codes in the table above
$KC failsig --card <KEY>-<id> --sha <sha> --check <name> --status failure --log ci.log --state "$HOME/.kojo/failsig.state"   # 20 = same failure already handled
```

## Failure modes

- Treating pending or missing CI as green, or handing off before the shepherd exits 0.
- Fixing the same CI failure again after a no-op push: check the signature first.
- Looping past 3 review or 3 CI-fix rounds instead of posting `needs-mukul`.
- Writing a parallel helper because the reuse list was not read.
- Claiming done without pasted proving output.

## Never

Merge, deploy or tag. Touch protected tests or CI. See holdout scenarios. Edit outside allowed paths. Install anything without the owner's yes. Write to Linear from a subagent. Put secrets in code or logs.
