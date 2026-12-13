# ctxr-software-factories: coverage manifest

**Result:** 100% covered. Every file hash-checked, every README and LEARNINGS read, every contact sheet looked at.
**Where:** `/workspace/ctxr-sf-import/full/ctxr-software-factories/` on the Grok box. the Owner's Mac was not touched in this pass.
**Date:** 11 Dec 2026 (IST).

## Stats

| Check | Result |
|---|---|
| Files SHA-256 verified | **4,378 / 4,378** |
| Top-level files read | 4 / 4 (README.md, INDEX.md, SYNTHESIS.md, ALL-DEMOS.md) |
| Video folders covered | 29 / 29 (4,372 files) |
| Orphan folder | 1: `.tmp-9b0sx3n6/` with 2 files (v.en-orig.json3, v.info.json), a leftover copy of the Cooke download. No unique content. |
| Frames | 4,169 total, 2,625 after near-duplicate removal |
| Contact sheets (6x6) | **85 / 85 inspected** |
| Full-res key frames read | 56 (slides and screens with small text) |
| ALL-DEMOS.md | Confirmed: it is the 29 READMEs joined (only frame paths are prefixed with the folder, plus about 168 separator characters) |

## Top-level files

| File | Lines | Read | Takeaway |
|---|---|---|---|
| README.md | 15 | yes | How to learn from the folder: README is the walkthrough, LEARNINGS the notes, frames the proof. |
| INDEX.md | 33 | yes | One row per video: date, title, length, frames, transcript source. |
| SYNTHESIS.md | 225 | yes | Cross-video themes from an earlier pass. Used as leads, re-checked against screens. |
| ALL-DEMOS.md | 21,303 | yes | Concatenation of the 29 READMEs. Nothing extra. |

## Videos

Columns: files = all files in the folder (README, LEARNINGS, transcripts, info, manifest, frames). Frames = total / after dedup. Sheets = contact sheets inspected. Full-res = key frames read at full size.

| # | Video | Files | Frames | Sheets | Full-res | One-line takeaway |
|---|---|---|---|---|---|---|
| 1 | Ona Day 1 (4Al_EIVkc6U) | 119 | 112 / 90 | 3/3 | 0 | Ground rules: zero human code, every PR public, agents run the whole SDLC. |
| 2 | Ona Day 2 (7DtaqZ0dg-k) | 103 | 96 / 44 | 2/2 | 0 | Short AGENTS.md pointing to `.agents/` docs; PR Reviewer is the first automation. |
| 3 | Ona Day 3 (yL3XEEF3Llw) | 106 | 99 / 37 | 2/2 | 2 | Spec with a Decision/Choice/Rationale table becomes single-concern issues with "Depends on #N". |
| 4 | Ona Day 4 (ELS-DvDT3Yg) | 145 | 138 / 88 | 3/3 | 1 | Low-risk policy: six objective criteria, engineers cannot self-classify. |
| 5 | Ona Day 5 (SgBITxT-LhM) | 150 | 143 / 72 | 2/2 | 2 | Per-domain quality grades (A to D) in `.agents/quality.md`; fixer only sees what is wired to it. |
| 6 | Ona Day 6 (7t_52lKysFg) | 129 | 122 / 58 | 2/2 | 1 | Prose design rules fail; token rules plus Storybook screenshots work. |
| 7 | Ona Day 7 (LU8Mo4z4fBI) | 93 | 86 / 21 | 1/1 | 2 | Close the operate-to-plan loop: feedback table, digest, human decides. |
| 8 | Ona Day 8 (-1_NTT9p_0g) | 119 | 112 / 32 | 1/1 | 1 | When building is cheap, deciding what to delete is the job; flags with owner and rollback date. |
| 9 | Ona Day 9 (3zlFEva26Eo) | 151 | 144 / 60 | 2/2 | 2 | Two factories side by side; Factory Dashboard with Emergency Stop and "failed planning" warning. |
| 10 | Pocock Full Walkthrough (-QFHIoCo-Ko) | 565 | 558 / 537 | 15/15 | 6 | Idea, PRD, kanban with blockers, loop over tickets, human QA; stay under about 100K tokens. |
| 11 | Ona Day 10 (00Ndri8q8LU) | 118 | 111 / 72 | 2/2 | 2 | 375 PRs in 11 days, 16 automations; every automation must end in a visible outcome. |
| 12 | Ayush Singh, Loops States Graph (7ClkDvIpCk8) | 288 | 281 / 70 | 2/2 | 1 | "A claim counts only if a command was run." |
| 13 | Uncle Bob LIVE (zcLPGC-tvgk) | 36 | 29 / 28 | 1/1 | 0 | Move rules out of prompts into tools that fail the run (CRAP score, mutation tests). Talking heads only. |
| 14 | Boundary 1 (tGbjIvvYuHE) | 268 | 261 / 240 | 7/7 | 3 | Four layers you can build or buy; feedback triage with measured repro-match. |
| 15 | Isenberg Full Course (_LCeJZFIsd4) | 239 | 232 / 189 | 6/6 | 3 | Factory = workflow + skills + domain knowledge: Isolate, Build, Prove, Ship. |
| 16 | Mastra (LzZ_FptHWqs) | 213 | 206 / 173 | 5/5 | 3 | Kanban factory; auto-start and auto-approve toggles off; triage table with confidence. |
| 17 | Ryan Cooke, WorkOS (HvboD89DyQ8) | 67 | 60 / 25 | 1/1 | 4 | Sandbox + model + repo is necessary, not enough. "Enforced gates, not prose." |
| 18 | Tereza Tížková, Factory (vGCJ7diEtrw) | 272 | 265 / 39 | 2/2 | 4 | Validation contract first; validators never saw the code; one drives the app as a user. |
| 19 | Dru Knox, Tessl (X6l4lpA0_NY) | 74 | 67 / 25 | 1/1 | 4 | Three loops (inner, outer, meta); metrics: automation, autonomy, quality. |
| 20 | Boundary 2, CodeTurtle (XUEfIxkdT2Q) | 168 | 161 / 144 | 4/4 | 1 | CODEOWNERS-style rules that run code to decide when a human must review. |
| 21 | Rody Davis, Antigravity (EFejzwBLAVo) | 99 | 92 / 82 | 3/3 | 2 | A factory that subtracts: policy file, read-only reviewers, FRESHNESS_REPORT per run. |
| 22 | Armin Ronacher (JNexz3Tbiu8) | 72 | 65 / 20 | 1/1 | 2 | Build the workshop first; waiting on humans must be durable. |
| 23 | Dex Horthy, 12 Rules (-NFMsM2y0Vk) | 238 | 231 / 173 | 5/5 | 1 | Forward and back pressure; label anything an agent wrote that goes out. |
| 24 | Steve Yegge, Gas Town (SRhXgeNluIk) | 45 | 38 / 37 | 2/2 | 3 | Five horsemen; stalls, pacing, ordering, human gates; delete before add. |
| 25 | Frank Coyle, Berkeley (438fSpJ-FjE) | 105 | 98 / 68 | 2/2 | 2 | Guardrails at hook points; ontology-backed gates (well-formed, fits shape, true, allowed). |
| 26 | Itamar Friedman, Qodo (u97zh6Rx8to) | 141 | 134 / 53 | 2/2 | 1 | "What is wrong" is not "what can go wrong": three risk axes, unknown is high risk. |
| 27 | Ishaan Dey, DeepMind (JNcLmpm7Gds) | 172 | 165 / 90 | 3/3 | 1 | Judgement is the last job; decide what deserves to exist. |
| 28 | Andrew Finch, Sonar (c3Zw3I_aowU) | 23 | 16 / 16 | 1/1 | 1 | Delegate as trust builds: risk band on every PR, block on missing evidence. |
| 29 | Lauren Tan (7_kbBlaCQ9k) | 54 | 47 / 42 | 2/2 | 1 | Fix the loop before automating it; buy trust cheapest first (seven verification layers). |
| | **Totals** | **4,372** | **4,169 / 2,625** | **85/85** | **56** | |

## Notes

- Sheet labels past one hour are wrong in Pocock, Boundary 1 and Tan (a frame at 1h00m10s shows "00:10"). Frame filenames are right; all citations use filenames.
- Friedman frame `0017_08m00s.jpg` is a blank screen; his risk-axes claim is cited from the transcript.

Sources: ctxr corpus on the Grok box (`/workspace/ctxr-sf-import/full/ctxr-software-factories/`), SHA-256 list, contact sheets in `/workspace/ctxr-contact-sheets/`, sheet script `/workspace/ctxr-coverage/sheets.py`, digest `/workspace/ctxr-coverage/digest_tldr_takeaways.md`.
