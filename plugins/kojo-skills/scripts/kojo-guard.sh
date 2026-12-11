#!/usr/bin/env bash
# Kojo guard: blocks shell commands that only the owner may run.
# Works as a Cursor beforeShellExecution hook (stdin {"command": "..."}) and as a
# Claude Code PreToolUse hook on Bash (stdin {"tool_input": {"command": "..."}}).
# Exit 0 + permission allow, or exit 2 + permission deny with the rule broken.
# This is a guardrail for honest mistakes, not a security boundary. Use branch
# protection for the real lock (see kojo-setup --protect).
# Tests: scripts/tests/test-kojo-guard.sh
set -u
INPUT="$(cat)"
CMD=""
PARSED=0
if command -v jq >/dev/null 2>&1; then
  CMD="$(printf '%s' "$INPUT" | jq -r '.command // .tool_input.command // empty' 2>/dev/null)" && PARSED=1
elif command -v python3 >/dev/null 2>&1; then
  CMD="$(printf '%s' "$INPUT" | python3 -c 'import sys,json
d=json.load(sys.stdin); print(d.get("command") or (d.get("tool_input") or {}).get("command") or "")' 2>/dev/null)" && PARSED=1
fi
# Fail closed: if the input could not be parsed, scan the raw input instead.
[ "$PARSED" = 1 ] || CMD="$INPUT"

deny() {
  MSG="Kojo rule: $1"
  printf '%s\n' "$MSG" >&2
  printf '{"continue":true,"permission":"deny","user_message":"%s","agent_message":"%s Hand this step to the owner in the merge packet."}\n' "$MSG" "$MSG"
  exit 2
}

if [ -z "$CMD" ]; then printf '{"continue":true,"permission":"allow"}\n'; exit 0; fi

# Normalize whitespace.
C="$(printf '%s' "$CMD" | tr '\n\t' '  ' | tr -s ' ')"
B='(^|[;&|("` ])'                       # command boundary
G="${B}git( +-[cC] +[^ ]+| +--[a-z-]+=[^ ]+)*"  # git plus global options (-c k=v, -C dir)
PROT='(main|master|staging)'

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
has "${G} +push( +[^ ]+)* +--delete +${PROT}( |$)"             && deny "never delete main or staging."
has "${G} +push( +-[-a-zA-Z]+)* +[^ ]+ +([^ ]*:)?(refs/heads/)?${PROT}( |$)" && deny "never push to main or staging. Push your kojo/<KEY>-<id>-<slug> branch and open a PR to staging."
has "${G} +(merge|rebase) +(.* )?(--onto +)?origin/(main|master)( |$)" && deny "branches come from origin/staging, never main."
has '(prisma +migrate +deploy|prisma +db +push|supabase +db +push|supabase +migration +up|rails +db:migrate|alembic +upgrade|drizzle-kit +(push|migrate)|knex +migrate:latest|typeorm +migration:run|dbmate +up|flyway +migrate)' \
  && deny "only the owner runs migrations on shared environments. Test on the PR's preview database through its own tooling, or hand the command to the owner."

printf '{"continue":true,"permission":"allow"}\n'
exit 0
