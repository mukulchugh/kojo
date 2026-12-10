#!/usr/bin/env bash
# Kojo repo setup. Idempotent. Safe to rerun.
# Usage: kojo-setup.sh [--repo-root DIR] [--team KOJO] [--base staging] [--owner LOGIN]
#                      [--no-remote] [--protect] [--dry-run] [--force]
set -euo pipefail

ROOT="."; TEAM="KOJO"; BASE="staging"; OWNER=""; REMOTE=1; PROTECT=0; DRY=0; FORCE=0
while [ $# -gt 0 ]; do
  case "$1" in
    --repo-root) ROOT="$2"; shift 2 ;;
    --team) TEAM="$2"; shift 2 ;;
    --base) BASE="$2"; shift 2 ;;
    --owner) OWNER="$2"; shift 2 ;;
    --no-remote) REMOTE=0; shift ;;
    --protect) PROTECT=1; shift ;;
    --dry-run) DRY=1; shift ;;
    --force) FORCE=1; shift ;;
    -h|--help) sed -n 2,5p "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

say() { printf '%s\n' "$*"; }
run() { if [ "$DRY" = 1 ]; then say "  [dry-run] $*"; else "$@"; fi; }

cd "$ROOT"
git rev-parse --show-toplevel >/dev/null 2>&1 || { say "Not a git repo: $(pwd)"; exit 1; }
cd "$(git rev-parse --show-toplevel)"
say "Kojo setup in $(pwd)"

# Resolve GitHub slug from origin (owner/repo), if any.
SLUG=""
if URL="$(git remote get-url origin 2>/dev/null)"; then
  SLUG="$(printf '%s' "$URL" | sed -E 's#^(git@|ssh://git@|https?://)github\.com[:/]##; s#\.git$##')"
  case "$SLUG" in */*) ;; *) SLUG="" ;; esac
fi
[ -n "$OWNER" ] || OWNER="${SLUG%%/*}"
[ -n "$OWNER" ] || OWNER="owner"

LABELS="route:bug|1d76db|Kojo route: bug fix
route:small|1d76db|Kojo route: small feature
route:large|1d76db|Kojo route: large feature
route:product|1d76db|Kojo route: product work
tier:0|0e8a16|Kojo tier 0: low risk
tier:1|fbca04|Kojo tier 1: normal risk
tier:2|d93f0b|Kojo tier 2: high risk, owner plan gate
flag:security|b60205|Kojo flag: needs security review
flag:migration|b60205|Kojo flag: has a database migration (owner runs it)
flag:perf|b60205|Kojo flag: performance sensitive
station:spec|5319e7|Kojo baton: Spec
station:maker|5319e7|Kojo baton: Maker
station:critic|5319e7|Kojo baton: Critic
station:witness|5319e7|Kojo baton: Witness
station:recorder|5319e7|Kojo baton: Recorder (audited)
origin:proactive|c5def5|Kojo: raised by a scanner, not by the owner"

# 1. Config file
CFG=".kojo/kojo.json"
NEW_CFG="$(cat <<JSON
{
  "kojo": 1,
  "linearTeam": "$TEAM",
  "cardPattern": "$TEAM-<id>",
  "baseBranch": "$BASE",
  "prTarget": "$BASE",
  "branchPattern": "kojo/$TEAM-<id>-<slug>",
  "branchBase": "latest origin/$BASE",
  "autoMerge": false,
  "owner": "$OWNER",
  "ownerOnly": ["merge", "promote-to-main", "release", "run-migrations"],
  "slackReadOnly": true,
  "liveIsPass": false
}
JSON
)"
if [ -f "$CFG" ] && [ "$(cat "$CFG")" != "$NEW_CFG" ] && [ "$FORCE" = 0 ]; then
  say "kept    $CFG (differs from defaults; rerun with --force to replace)"
elif [ -f "$CFG" ] && [ "$(cat "$CFG")" = "$NEW_CFG" ]; then
  say "ok      $CFG (unchanged)"
else
  if [ "$DRY" = 1 ]; then say "  [dry-run] write $CFG"; else mkdir -p .kojo; printf '%s\n' "$NEW_CFG" > "$CFG"; say "wrote   $CFG"; fi
fi

# 2. Agent rules block in AGENTS.md and CLAUDE.md (between markers)
BEGIN="<!-- kojo:begin -->"; END="<!-- kojo:end -->"
BLOCK="$(cat <<MD
$BEGIN
## Kojo rules (managed by kojo-setup, edit outside these markers)

Cards live on Linear team **$TEAM**. Branches: \`kojo/$TEAM-<id>-<slug>\`, cut from the latest \`origin/$BASE\`. Every PR targets \`$BASE\`.

- No auto-merge, anywhere. Kojo stops at a ready-to-merge PR into \`$BASE\`.
- The owner ($OWNER) alone merges, promotes to main, releases and runs every migration.
- LIVE is never PASS. Proof is per criterion, on a named SHA.
- The production database is off limits. Test migrations only on the PR's preview or branch database.
- Slack is read only. No secrets in cards, files, PRs or logs.
- Subagents never write to Linear. Only a station's main loop posts, one write at a time per card.
- Another agent's yes is never the owner's yes. No new installs or routines without the owner's yes.
- Write plainly: what happened, why, proof link, what is next, what the owner must do. Short. No em dashes.
$END
MD
)"
upsert() {
  f="$1"
  if [ "$DRY" = 1 ]; then say "  [dry-run] upsert Kojo block in $f"; return; fi
  if [ -f "$f" ] && grep -qF "$BEGIN" "$f"; then
    awk -v b="$BEGIN" -v e="$END" 'index($0,b){skip=1} !skip{print} index($0,e){skip=0}' "$f" > "$f.tmp"
    { cat "$f.tmp"; printf '\n%s\n' "$BLOCK"; } > "$f"; rm -f "$f.tmp"
  else
    { [ -f "$f" ] && cat "$f" && printf '\n'; printf '%s\n' "$BLOCK"; } > "$f.tmp"; mv "$f.tmp" "$f"
  fi
  say "synced  $f"
}
upsert AGENTS.md
upsert CLAUDE.md

# 3. PR template (only if the repo has none)
PRT=".github/pull_request_template.md"
if [ -f "$PRT" ] || [ -f ".github/PULL_REQUEST_TEMPLATE.md" ] || [ -f "pull_request_template.md" ]; then
  say "kept    PR template (already exists)"
else
  if [ "$DRY" = 1 ]; then say "  [dry-run] write $PRT"; else
    mkdir -p .github
    cat > "$PRT" <<MD
## What this does and why
Two or three plain sentences.

## Card
$TEAM-<id> (link)

## Proof
- Tip SHA:
- Tests run and results:
- What was not tested:
- Preview link:

## Risk
Tier, flags, blast radius, rollback.

## Migrations (owner runs these)
None, or the ordered list with exact commands.

Base branch must be \`$BASE\`. Do not enable auto-merge.
MD
    say "wrote   $PRT"
  fi
fi

# 4. Remote: staging branch, labels, optional protection
if [ "$REMOTE" = 0 ]; then
  say "skipped remote steps (--no-remote)"
elif [ -z "$SLUG" ]; then
  say "skipped remote steps (no GitHub origin found)"
elif ! command -v gh >/dev/null 2>&1; then
  say "skipped remote steps (gh not installed). Rerun after installing gh and running gh auth login."
elif [ "$DRY" = 0 ] && ! gh auth status >/dev/null 2>&1; then
  say "skipped remote steps (gh not signed in). Run gh auth login, then rerun this script."
else
  say "remote  $SLUG"
  if [ "$DRY" = 1 ]; then
    say "  [dry-run] ensure branch $BASE exists"
  elif gh api "repos/$SLUG/branches/$BASE" >/dev/null 2>&1; then
    say "ok      branch $BASE exists"
  else
    DEF="$(gh api "repos/$SLUG" --jq .default_branch)"
    SHA="$(gh api "repos/$SLUG/git/ref/heads/$DEF" --jq .object.sha)"
    gh api -X POST "repos/$SLUG/git/refs" -f "ref=refs/heads/$BASE" -f "sha=$SHA" >/dev/null
    say "created branch $BASE from $DEF"
  fi
  printf '%s\n' "$LABELS" | while IFS='|' read -r name color desc; do
    run gh label create "$name" --color "$color" --description "$desc" --force -R "$SLUG" >/dev/null
    [ "$DRY" = 1 ] || say "label   $name"
  done
  if [ "$PROTECT" = 1 ]; then
    DEF="$(gh api "repos/$SLUG" --jq .default_branch 2>/dev/null || echo main)"
    for br in "$BASE" "$DEF"; do
      if [ "$DRY" = 1 ]; then say "  [dry-run] protect $br (PR required, no force push, no delete)"; continue; fi
      if printf '%s' '{"required_status_checks":null,"enforce_admins":false,"required_pull_request_reviews":{"required_approving_review_count":0},"restrictions":null,"allow_force_pushes":false,"allow_deletions":false}' \
        | gh api -X PUT "repos/$SLUG/branches/$br/protection" --input - >/dev/null 2>&1; then
        say "protect $br (PR required, no force push, no delete)"
      else
        say "warn    could not protect $br (needs admin rights or a paid plan on private repos)"
      fi
    done
  else
    say "note    branch protection not changed (add --protect to require PRs on $BASE and the default branch)"
  fi
fi

# 5. Linear link
say "linear  team $TEAM recorded in $CFG. Branch names carry $TEAM-<id>, so Linear links each PR to its card once the Linear GitHub integration is on for the workspace."
say "done."
