#!/usr/bin/env bash
# Kojo repo setup (v2.1.0). Idempotent. Safe to rerun.
# Usage: kojo-setup.sh [--repo-root DIR] [--team KEY] [--base staging] [--owner LOGIN]
#                      [--no-remote] [--protect] [--dry-run]
#        kojo-setup.sh --init     [--repo-root DIR] [--team KEY] [--base B] [--owner LOGIN] [--dry-run]
#        kojo-setup.sh --baseline [--repo-root DIR] [--no-run] [--dry-run]
# Last line is "changes: N". A rerun on a set-up repo prints "changes: 0".
# kojo.json at the repo root is the one Kojo file (schemas/kojo.schema.json). This script
# writes it only when absent and never overwrites it; --baseline changes only ratchet.baseline.
set -euo pipefail

ROOT="."; TEAM=""; TEAM_SET=0; BASE=""; OWNER=""; REMOTE=1; PROTECT=0; DRY=0; MODE="full"; RUNCMDS=1
while [ $# -gt 0 ]; do
  case "$1" in
    --repo-root) ROOT="$2"; shift 2 ;;
    --team) TEAM="$2"; TEAM_SET=1; shift 2 ;;
    --base) BASE="$2"; shift 2 ;;
    --owner) OWNER="$2"; shift 2 ;;
    --no-remote) REMOTE=0; shift ;;
    --protect) PROTECT=1; shift ;;
    --dry-run) DRY=1; shift ;;
    --init) MODE="init"; shift ;;
    --baseline) MODE="baseline"; shift ;;
    --no-run) RUNCMDS=0; shift ;;
    --force) echo "--force was removed in v2.1.0: kojo.json is never overwritten. Edit it in an owner PR." >&2; exit 2 ;;
    -h|--help) sed -n 2,9p "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

say() { printf '%s\n' "$*"; }
CHANGES=0
changed() { CHANGES=$((CHANGES + 1)); }

# Inputs are written into JSON and Markdown, so keep them to safe characters.
[ "$TEAM_SET" = 0 ] || [[ "$TEAM" =~ ^[A-Z][A-Z0-9]{1,9}$ ]] || { echo "--team must be 2 to 10 uppercase letters or digits, got: $TEAM" >&2; exit 2; }
[ -z "$BASE" ] || [[ "$BASE" =~ ^[A-Za-z0-9._/-]+$ ]] || { echo "--base has unsafe characters: $BASE" >&2; exit 2; }
[ -z "$OWNER" ] || [[ "$OWNER" =~ ^[A-Za-z0-9-]+$ ]] || { echo "--owner must be a GitHub login, got: $OWNER" >&2; exit 2; }
run() { if [ "$DRY" = 1 ]; then say "  [dry-run] $*"; else "$@"; fi; }

# kojo-check.py does every read (detect, counts, config); this script does the writes.
HERE="$(cd "$(dirname "$0")" && pwd)"
KC=""
for c in "${KOJO_PLUGIN_ROOT:-}" "${CLAUDE_PLUGIN_ROOT:-}" "$HERE/../../.."; do
  if [ -n "$c" ] && [ -f "$c/scripts/kojo-check.py" ] && [ -f "$c/schemas/kojo.schema.json" ]; then KC="$(cd "$c" && pwd)/scripts/kojo-check.py"; break; fi
done
[ -n "$KC" ] || { echo "kojo-check.py not found. FIX: export KOJO_PLUGIN_ROOT=<path to the kojo-skills plugin> and rerun." >&2; exit 1; }
command -v python3 >/dev/null 2>&1 || { echo "python3 not found. FIX: install python3 (3.8+), then rerun." >&2; exit 1; }

cd "$ROOT"
git rev-parse --show-toplevel >/dev/null 2>&1 || { say "Not a git repo: $(pwd)"; exit 1; }
cd "$(git rev-parse --show-toplevel)"
say "Kojo setup in $(pwd)"
CFG="kojo.json"

# Resolve GitHub slug from origin (owner/repo), if any.
SLUG=""
if URL="$(git remote get-url origin 2>/dev/null)"; then
  SLUG="$(printf '%s' "$URL" | sed -E 's#^(git@|ssh://git@|https?://)github\.com[:/]##; s#\.git$##')"
  case "$SLUG" in */*) ;; *) SLUG="" ;; esac
fi
OWNER_SET=0; [ -z "$OWNER" ] || OWNER_SET=1
[ -n "$OWNER" ] || OWNER="${SLUG%%/*}"
[ -n "$OWNER" ] || OWNER="owner"
[[ "$OWNER" =~ ^[A-Za-z0-9-]+$ ]] || { echo "--owner must be a GitHub login, got: $OWNER" >&2; exit 2; }

# 1. kojo.json: write only when absent; otherwise print the proposed diff and keep it.
init_config() {
  local args=(detect --repo-root .)
  [ -z "$TEAM" ] || args+=(--team "$TEAM")
  [ -z "$BASE" ] || args+=(--base "$BASE")
  [ "$OWNER_SET" = 0 ] || args+=(--owner "$OWNER")
  if [ -f "$CFG" ]; then
    local diff rc=0
    diff="$(python3 "$KC" "${args[@]}" --diff "$CFG")" || rc=$?
    if [ "$rc" = 0 ]; then say "ok      $CFG (unchanged)"
    elif [ "$rc" = 1 ]; then
      say "kept    $CFG (exists, never overwritten). Proposed changes for an owner PR:"
      printf '%s\n' "$diff" | sed 's/^/        /'
    else say "kept    $CFG (unreadable, never overwritten)"; printf '%s\n' "$diff"; fi
  else
    local body
    body="$(python3 "$KC" "${args[@]}")"
    if [ "$DRY" = 1 ]; then say "  [dry-run] write $CFG"; else printf '%s\n' "$body" > "$CFG"; say "wrote   $CFG"; changed; fi
  fi
  for f in .kojo/kojo.json .kojo/design.json .kojo/ratchet-baseline.json; do
    if [ -f "$f" ]; then say "note    old split file $f found. kojo.json replaces it: move its values into kojo.json and delete it in the setup PR."; fi
  done
  if [ -f "$CFG" ]; then python3 "$KC" config "$CFG" | sed 's/^/        /' || true; fi
  return 0
}

# --baseline: capture real counts and update only ratchet.baseline inside kojo.json.
baseline() {
  [ -f "$CFG" ] || { say "No $CFG at the repo root. FIX: run kojo-setup.sh --init first."; say "changes: 0"; exit 1; }
  if ! python3 "$KC" config "$CFG" >/dev/null; then
    python3 "$KC" config "$CFG" || true
    say "FIX: fix $CFG first (lines above), then rerun --baseline."; say "changes: 0"; exit 1
  fi
  local cargs=(counts --repo-root . --json) counts head base res rc=0
  [ "$RUNCMDS" = 1 ] || cargs+=(--no-run)
  counts="$(python3 "$KC" "${cargs[@]}")" || { printf '%s\n' "$counts"; say "Could not capture counts. FIX: see the lines above, then rerun --baseline."; say "changes: 0"; exit 1; }
  head="$(git rev-parse HEAD)"
  base="$(python3 -c 'import json,sys;print((json.load(open(sys.argv[1])).get("repo") or {}).get("defaultBaseBranch",""))' "$CFG")"
  if [ -n "$base" ] && git rev-parse --verify --quiet "refs/remotes/origin/$base" >/dev/null && [ "$(git rev-parse "origin/$base")" != "$head" ]; then
    say "warn    HEAD $head is not origin/$base. Capture the baseline on the base branch tip."
  fi
  if [ "$DRY" = 1 ]; then say "  [dry-run] would set ratchet.baseline to: $counts"; return 0; fi
  res="$(KOJO_COUNTS="$counts" python3 - "$CFG" <<'PY'
import json, os, sys
path = sys.argv[1]
with open(path, encoding="utf-8") as f:
    cfg = json.load(f)
new = json.loads(os.environ["KOJO_COUNTS"])
old = cfg["ratchet"].get("baseline")
same = isinstance(old, dict) and old.get("commitSha") == new["baseline"]["commitSha"] and old.get("counts") == new["baseline"]["counts"]
for n in new["notes"]:
    print("note    " + n)
if same:
    print("ok      kojo.json ratchet.baseline (unchanged at %s)" % old["commitSha"][:12])
    sys.exit(0)
cfg["ratchet"]["baseline"] = new["baseline"]
tmp = path + ".kojo-tmp"
with open(tmp, "w", encoding="utf-8") as f:
    json.dump(cfg, f, indent=2, ensure_ascii=False)
    f.write("\n")
os.replace(tmp, path)
print("synced  kojo.json ratchet.baseline (%s)" % ", ".join("%s %d" % kv for kv in new["baseline"]["counts"].items()))
sys.exit(10)
PY
)" || rc=$?
  printf '%s\n' "$res"
  if [ "$rc" = 10 ]; then changed; elif [ "$rc" != 0 ]; then say "Could not update $CFG."; say "changes: $CHANGES"; exit 1; fi
  say "next    commit kojo.json in an owner-approved PR; agents never refresh the baseline."
}

if [ "$MODE" = baseline ]; then baseline; say "done."; say "changes: $CHANGES"; exit 0; fi
# The team key is settled before anything is written: --team, else the key in an existing kojo.json.
# kojo.json is never overwritten, so an explicit --team must match the key already in it.
CFG_KEY=""
if [ -f "$CFG" ]; then
  CFG_KEY="$(python3 -c 'import json,re,sys;m=re.match(r"^\^?([A-Z][A-Z0-9]{1,9})-",(json.load(open(sys.argv[1])).get("repo") or {}).get("issueKeyPattern",""));print(m.group(1) if m else "")' "$CFG" 2>/dev/null || true)"
fi
[ "$TEAM_SET" = 1 ] || TEAM="$CFG_KEY"
[ -n "$TEAM" ] || { echo "no team key: pass --team KEY or set repo.issueKeyPattern in kojo.json (for example ^ABC-[0-9]+$). Nothing was written." >&2; exit 2; }
if [ -f "$CFG" ] && [ "$CFG_KEY" != "$TEAM" ]; then
  echo "kojo.json repo.issueKeyPattern has ${CFG_KEY:-no single team key}, but --team is $TEAM. kojo.json is never overwritten. FIX: set repo.issueKeyPattern to ^$TEAM-[0-9]+\$ in an owner PR, or rerun without --team. Nothing was written." >&2
  exit 2
fi
init_config
if [ "$MODE" = init ]; then
  say "next    python3 $KC config --repo-root .   then kojo-setup.sh --baseline"
  say "done."; say "changes: $CHANGES"; exit 0
fi
[ -n "$BASE" ] || BASE="$(python3 -c 'import json,sys;print((json.load(open(sys.argv[1])).get("repo") or {}).get("defaultBaseBranch","staging"))' "$CFG" 2>/dev/null || echo staging)"
[[ "$BASE" =~ ^[A-Za-z0-9._/-]+$ ]] || BASE="staging"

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
station:sentinel|5319e7|Kojo baton: Sentinel (security pass)
station:inquiry|5319e7|Kojo baton: Inquiry (research brief or prototype)
station:scribe|5319e7|Kojo baton: Scribe (docs PR)
station:recorder|5319e7|Kojo baton: Recorder (audited)
origin:proactive|c5def5|Kojo: raised by a scanner, not by the owner
risk-blast:low|c2e0c6|Kojo risk axis: blast radius low
risk-blast:medium|fbca04|Kojo risk axis: blast radius medium
risk-blast:high|b60205|Kojo risk axis: blast radius high (unknown counts as high)
risk-complexity:low|c2e0c6|Kojo risk axis: complexity low
risk-complexity:medium|fbca04|Kojo risk axis: complexity medium
risk-complexity:high|b60205|Kojo risk axis: complexity high (unknown counts as high)
risk-damage:low|c2e0c6|Kojo risk axis: potential damage low
risk-damage:medium|fbca04|Kojo risk axis: potential damage medium
risk-damage:high|b60205|Kojo risk axis: potential damage high (unknown counts as high)
agent-authored|bfdadc|Written by a Kojo station, reviewed by a person
needs-owner|d93f0b|Waiting on the owner (counts toward the WIP cap of 5)
kojo:stop|000000|Kojo stop flag: no new dispatch (owner sets and clears)"

# 2. Agent rules block in AGENTS.md and CLAUDE.md (between markers)
BEGIN="<!-- kojo:begin -->"; END="<!-- kojo:end -->"
# A heredoc inside $( ) with a lone quote (agent's) breaks bash 3.2 (macOS), so it lives in a function.
kojo_block() {
cat <<MD
$BEGIN
## Kojo rules (managed by kojo-setup, edit outside these markers)

Cards live on tracker team **$TEAM**. Branches: \`kojo/$TEAM-<id>-<slug>\`, cut from the latest \`origin/$BASE\`. Every PR targets \`$BASE\`.

- No auto-merge, anywhere. Kojo stops at a ready-to-merge PR into \`$BASE\`.
- The owner ($OWNER) alone merges, promotes to main, releases and runs every migration.
- LIVE is never PASS. Proof is per criterion, on a named SHA.
- The production database is off limits. Test migrations only on the PR's preview or branch database.
- Chat is read only. No secrets in cards, files, PRs or logs. Queue, tracker and edge secrets live only in the edge host's env vars.
- Subagents never write to the tracker. Only a station's main loop posts, one write at a time per card.
- Another agent's yes is never the owner's yes. No new installs or routines without the owner's yes.
- Every run ends visibly: PASS with proof, or a needs-owner note with what was tried. At most 5 Kojo PRs wait on the owner.
- Write plainly: what happened, why, proof link, what is next, what the owner must do. Short. No em dashes.
$END
MD
}
BLOCK="$(kojo_block)"
upsert() {
  f="$1"
  if [ "$DRY" = 1 ]; then say "  [dry-run] upsert Kojo block in $f"; return; fi
  if [ -f "$f" ] && grep -qF "$BEGIN" "$f"; then
    # Drop the old block and trailing blank lines, so reruns are byte-identical.
    awk -v b="$BEGIN" -v e="$END" 'index($0,b){skip=1} !skip{l[++n]=$0} index($0,e){skip=0}
      END{while(n>0 && l[n]=="") n--; for(i=1;i<=n;i++) print l[i]}' "$f" > "$f.base"
    { if [ -s "$f.base" ]; then cat "$f.base"; printf '\n'; fi; printf '%s\n' "$BLOCK"; } > "$f.tmp"; rm -f "$f.base"
  else
    { if [ -f "$f" ]; then cat "$f"; printf '\n'; fi; printf '%s\n' "$BLOCK"; } > "$f.tmp"
  fi
  if [ -f "$f" ] && cmp -s "$f" "$f.tmp"; then rm -f "$f.tmp"; say "ok      $f (unchanged)"; return; fi
  mv "$f.tmp" "$f"; say "synced  $f"; changed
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

## Before/After (one row per criterion, pasted proof below)
| Criterion | Before | After | Proof |
|---|---|---|---|

Base branch must be \`$BASE\`. Do not enable auto-merge.

Written by Kojo (<station>)
MD
    say "wrote   $PRT"; changed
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
    say "created branch $BASE from $DEF"; changed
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

# 5. Tracker link
say "tracker team $TEAM (repo.issueKeyPattern in $CFG). Branch names carry $TEAM-<id>, so a tracker with a repo host integration (for example Linear with GitHub) links each PR to its card once that integration is on for the workspace."
say "done."
say "changes: $CHANGES"
