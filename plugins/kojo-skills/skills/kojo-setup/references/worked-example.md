# Worked example: dry run in a fresh repo

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. Kojo has not run a live card yet. Real artifacts used: the `kojo-setup.sh` script in this plugin and its rerun test (`scripts/tests/test_kojo_setup.py`).


1. Confirm repo: `git rev-parse --show-toplevel` and `git remote get-url origin` (a GitHub URL).
2. Preview: `bash scripts/kojo-setup.sh --dry-run --team APP`. Tell the owner: "It will write `.kojo/kojo.json`, add the Kojo block to `AGENTS.md` and `CLAUDE.md`, and create the missing Kojo labels. It will not touch branch protection."
3. Owner says go. Run without `--dry-run`: last line `changes: N`.
4. Rerun: last line `changes: 0` (idempotent).
5. Report: wrote, kept, created lists, plus What did not run: "branch protection (not requested), Linear GitHub integration (workspace setting, owner only)".

The repo's own hooks, MCP config and `.env` were left untouched and unsourced.
