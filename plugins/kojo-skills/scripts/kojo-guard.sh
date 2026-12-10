#!/usr/bin/env bash
# Kojo guard: blocks shell commands that only the owner may run.
# Works as a Cursor beforeShellExecution hook (stdin {"command": "..."}) and as a
# Claude Code PreToolUse hook on Bash (stdin {"tool_input": {"command": "..."}}).
# This is a guardrail for honest mistakes, not a security boundary. Use branch
# protection for the real lock (see kojo-setup --protect).
set -u
INPUT="$(cat)"
CMD=""
if command -v jq >/dev/null 2>&1; then
  CMD="$(printf '%s' "$INPUT" | jq -r '.command // .tool_input.command // empty' 2>/dev/null || true)"
elif command -v python3 >/dev/null 2>&1; then
  CMD="$(printf '%s' "$INPUT" | python3 -c 'import sys,json
try:
    d=json.load(sys.stdin); print(d.get("command") or (d.get("tool_input") or {}).get("command") or "")
except Exception:
    print("")' 2>/dev/null || true)"
fi

deny() {
  MSG="Kojo rule: $1"
  printf '%s\n' "$MSG" >&2
  printf '{"continue":true,"permission":"deny","user_message":"%s","agent_message":"%s Hand this step to the owner in the merge packet."}\n' "$MSG" "$MSG"
  exit 2
}

if [ -z "$CMD" ]; then printf '{"continue":true,"permission":"allow"}\n'; exit 0; fi

# Normalize whitespace.
C="$(printf '%s' "$CMD" | tr '\n' ' ' | tr -s ' ')"

has() { printf '%s' "$C" | grep -Eq -- "$1"; }

has '(^|[;&| ])gh +pr +merge( |$)'                       && deny "only the owner merges. Do not run gh pr merge or enable auto-merge."
has '(^|[;&| ])gh +pr +(create|edit).*(--base|-B)[ =]+(main|master)( |$)' && deny "PRs target staging, never main."
has '(^|[;&| ])gh +api .*(-X|--method)[ =]*(PUT|POST).*(/merge|/auto-merge)' && deny "only the owner merges."
has '(^|[;&| ])gh +release +create'                     && deny "only the owner tags and releases."
has '(^|[;&| ])git +push .*--tags'                      && deny "only the owner tags and releases."
has '(^|[;&| ])git +push .*(--force|-f)( |$)' && ! has '--force-with-lease' && deny "no plain force push. Use --force-with-lease on your own kojo/ branch."
has '(^|[;&| ])git +push( +-[-a-zA-Z]+)* +[^ ]+ +([^ ]*:)?(refs/heads/)?(main|master|staging)( |$)' && deny "never push to main or staging. Push your kojo/KOJO-<id>-<slug> branch and open a PR to staging."
has '(^|[;&| ])git +(merge|rebase) +.*(--onto +)?origin/main( |$)' && deny "branches come from origin/staging, never main."
has '(prisma +migrate +deploy|supabase +db +push|supabase +migration +up|rails +db:migrate|alembic +upgrade|drizzle-kit +(push|migrate)|knex +migrate:latest|typeorm +migration:run|dbmate +up|flyway +migrate)' \
  && deny "only the owner runs migrations on shared environments. Test on the PR's preview database through its own tooling, or hand the command to the owner."

printf '{"continue":true,"permission":"allow"}\n'
exit 0
