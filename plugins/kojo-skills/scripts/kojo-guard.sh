#!/usr/bin/env bash
# Kojo guard: blocks shell commands and file edits that only the owner may run.
# Cursor beforeShellExecution hook (stdin {"command": "..."}), Claude Code PreToolUse
# hook on Bash (stdin {"tool_input": {"command": "..."}}) and on Write|Edit|MultiEdit|
# NotebookEdit (stdin {"tool_input": {"file_path": "..."}}).
# Exit 0 + permission allow, or exit 2 + permission deny naming the rule broken.
# v2.0.0 (#26): blocks shell writes to protected Kojo files, refuses to run when its
# own SHA-256 does not match kojo-guard.sh.sha256 (tamper check), and blocks trusting
# a repo's own git hooks, MCP servers or .env without the owner's yes.
# v2.1.0: kojo.json (the repo's one Kojo config and ratchet baseline) is owner-approved only:
# Write/Edit and shell writes to it, and kojo-setup.sh --baseline, return "ask" so the owner
# approves each one. Reads (cat, jq, kojo-check.py config) stay allowed.
# A guardrail for honest mistakes and injected instructions, not a security boundary.
# Branch protection is the real lock (kojo-setup --protect).
# Tests: scripts/tests/test-kojo-guard.sh. Self-check: kojo-guard.sh --verify
set -u
SELF="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"

sha_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  elif command -v python3 >/dev/null 2>&1; then python3 -c 'import hashlib,sys;print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$1"
  else echo none; fi
}

tamper_state() {  # prints ok, mismatch or missing
  local want got
  [ -f "$SELF.sha256" ] || { echo missing; return; }
  want="$(tr -d ' \n' < "$SELF.sha256")"
  got="$(sha_of "$SELF")"
  if [ "$want" = "$got" ]; then echo ok; else echo mismatch; fi
}

if [ "${1:-}" = "--verify" ]; then
  st="$(tamper_state)"
  echo "kojo-guard: $st"
  if [ "$st" = ok ]; then exit 0; fi
  echo "FIX:  the owner re-pins it: sha256sum kojo-guard.sh | cut -d' ' -f1 > kojo-guard.sh.sha256" >&2
  exit 3
fi

deny() {
  MSG="Kojo rule: $1"
  printf '%s\n' "$MSG" >&2
  printf '{"continue":true,"permission":"deny","user_message":"%s","agent_message":"%s Hand this step to the owner in the merge packet.","hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"%s"}}\n' "$MSG" "$MSG" "$MSG"
  exit 2
}

ask() {
  MSG="Kojo rule: $1"
  printf '%s\n' "$MSG" >&2
  printf '{"continue":true,"permission":"ask","user_message":"%s","agent_message":"%s Wait for the owner to approve, or put the change in the merge packet.","hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"ask","permissionDecisionReason":"%s"}}\n' "$MSG" "$MSG" "$MSG"
  exit 0
}

if [ "$(tamper_state)" = mismatch ]; then
  deny "the guard does not match kojo-guard.sh.sha256 (tamper check). Only the owner changes the guard."
fi

INPUT="$(cat)"
CMD=""
FILE=""
PARSED=0
if command -v jq >/dev/null 2>&1; then
  if CMD="$(printf '%s' "$INPUT" | jq -r '.command // .tool_input.command // empty' 2>/dev/null)" \
     && FILE="$(printf '%s' "$INPUT" | jq -r '.tool_input.file_path // .tool_input.notebook_path // .file_path // empty' 2>/dev/null)"; then
    PARSED=1
  fi
elif command -v python3 >/dev/null 2>&1; then
  if OUTP="$(printf '%s' "$INPUT" | python3 -c 'import sys,json
d=json.load(sys.stdin); t=d.get("tool_input") or {}
print((d.get("command") or t.get("command") or "").replace("\n"," "))
print(t.get("file_path") or t.get("notebook_path") or d.get("file_path") or "")' 2>/dev/null)"; then
    PARSED=1
    CMD="$(printf '%s\n' "$OUTP" | sed -n 1p)"
    FILE="$(printf '%s\n' "$OUTP" | sed -n 2p)"
  fi
fi
# Fail closed: input that does not parse is scanned raw.
[ "$PARSED" = 1 ] || CMD="$INPUT"

PROT='(kojo-guard\.sh|\.github/workflows/|KOJO-RULES\.md|hooks\.json|skills\.lock\.json)'
KJ='(^|[^A-Za-z0-9._-])kojo\.json([^A-Za-z0-9._-]|$)'

if [ -n "$FILE" ] && printf '%s' "$FILE" | grep -Eq -- "$PROT"; then
  deny "protected Kojo file ($FILE). Workflows, hooks, the guard, KOJO-RULES.md and skills.lock.json change only through an owner-merged PR."
fi
if [ -n "$FILE" ] && printf '%s' "$FILE" | grep -Eq -- '(^|/)kojo\.json$'; then
  ask "kojo.json is the owner's repo config and ratchet baseline ($FILE). Edit it only with the owner's approval."
fi

if [ -z "$CMD" ]; then printf '{"continue":true,"permission":"allow"}\n'; exit 0; fi

C="$(printf '%s' "$CMD" | tr '\n\t' '  ' | tr -s ' ')"
B='(^|[;&|(` ])'
G="${B}git( +-[cC] +[^ ]+| +--[a-z-]+=[^ ]+)*"
PROTB='(main|master|staging)'

has() { printf '%s' "$C" | grep -Eq -- "$1"; }

has "${B}gh +pr +merge( |$)"                                   && deny "only the owner merges. Do not run gh pr merge or enable auto-merge."
has "${B}gh +pr +(create|edit) .*(--base|-B)[ =]+(main|master)( |$)" && deny "PRs target staging, never main."
has "${B}gh +api .*(-X|--method)[ =]*(PUT|POST).*(/merge|/auto-merge)" && deny "only the owner merges."
has "${B}gh +api +graphql.*(mergePullRequest|enablePullRequestAutoMerge)" && deny "only the owner merges."
has "${B}gh +release +create"                                  && deny "only the owner tags and releases."
has "${G} +tag( |$)" && ! has "${G} +tag( +(-l|--list)( |$)|$| +--contains)" && deny "only the owner tags and releases."
has "${G} +push .*--tags"                                      && deny "only the owner tags and releases."
has "${G} +push .*(--force|-f)( |$)"                           && deny "no plain force push. Use --force-with-lease on your own kojo/ branch."
has "${G} +push( +[^ ]+)* +\+[^ ]+"                            && deny "no plain force push (+refspec). Use --force-with-lease on your own kojo/ branch."
has "${G} +push( +[^ ]+)* +--delete +${PROTB}( |$)"           && deny "never delete main or staging."
has "${G} +push( +-[-a-zA-Z]+)* +[^ ]+ +([^ ]*:)?(refs/heads/)?${PROTB}( |$)" && deny "never push to main or staging. Push your kojo/<KEY>-<id>-<slug> branch and open a PR to staging."
has "${G} +(merge|rebase) +(.* )?(--onto +)?origin/(main|master)( |$)" && deny "branches come from origin/staging, never main."
has '(prisma +migrate +deploy|prisma +db +push|supabase +db +push|supabase +migration +up|rails +db:migrate|alembic +upgrade|drizzle-kit +(push|migrate)|knex +migrate:latest|typeorm +migration:run|dbmate +up|flyway +migrate)' \
  && deny "only the owner runs migrations on shared environments. Test on the PR's preview database, or hand the command to the owner."

# Protected files: no writes through the shell.
if has "$PROT"; then
  has ">>? *[^ ]*$PROT" && deny "no shell writes to protected Kojo files (redirect). They change only through an owner-merged PR."
  has "${B}(tee|mv|cp|rm|chmod|chown|truncate|ln|dd|install|rsync|unlink|shred|python3?|node|ruby|perl|bun|deno)( |$)" \
    && deny "no shell writes to protected Kojo files (workflows, hooks, the guard, KOJO-RULES.md, skills.lock.json)."
  has "${B}sed( +[^ ]+)* +(-[a-zA-Z]*i|--in-place)" && deny "no in-place edits of protected Kojo files."
  has "${B}awk +-i" && deny "no in-place edits of protected Kojo files."
  has "${G} +(checkout|restore|rm|mv|apply|am|stash)( |$)" && deny "no git rewrites of protected Kojo files; ask the owner."
fi

# kojo.json: shell writes need the owner's approval. A lone kojo-check.py run only reads it.
if has "$KJ" && ! has "^ *(python3? +)?[^ ;&|<>]*kojo-check\.py( +[^;&|<>]*)?$"; then
  KJMSG="kojo.json is the owner's repo config and ratchet baseline. Change it only with the owner's approval."
  has ">>? *([^ ]*/)?kojo\.json" && ask "$KJMSG (redirect)"
  has "${B}(tee|mv|cp|rm|chmod|chown|truncate|ln|dd|install|rsync|unlink|shred|python3?|node|ruby|perl|bun|deno|sponge)( |$)" && ask "$KJMSG"
  has "${B}sed( +[^ ]+)* +(-[a-zA-Z]*i|--in-place)" && ask "$KJMSG (in-place edit)"
  has "${B}awk +-i" && ask "$KJMSG (in-place edit)"
  has "${G} +(checkout|restore|rm|mv|apply|am|stash)( |$)" && ask "$KJMSG (git rewrite)"
fi
has "${B}([^ ]*/)?kojo-setup(\.sh)?( +[^;&|]*)? +--baseline" && ! has "--dry-run" \
  && ask "refreshing ratchet.baseline in kojo.json needs the owner's approval."

# Never trust a repo's own hooks, MCP servers or env without the owner's yes.
has "${G} +config( +--[a-z]+)* +core\.hooksPath"      && deny "a repo's own git hooks run only with the owner's yes."
has "${B}direnv +allow"                               && deny "loading a repo's .envrc needs the owner's yes."
has "${B}(source|\.) +[^ ]*\.env([^a-zA-Z]|$)"         && deny "sourcing a repo's .env needs the owner's yes."
has 'export +\$\( *(cat|grep|sed)[^)]*\.env'           && deny "exporting a repo's .env needs the owner's yes."
has "${B}(claude|codex|gemini|cursor-agent) +mcp +add" && deny "adding an MCP server needs the owner's yes."
has '(--dangerously-skip-permissions|--dangerously-bypass-approvals-and-sandbox|--yolo( |$))' && deny "never disable agent permission checks."

printf '{"continue":true,"permission":"allow"}\n'
exit 0
