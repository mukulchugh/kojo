#!/usr/bin/env bash
# Table test for kojo-guard.sh. Exit 0 when every case matches.
set -u
GUARD="$(cd "$(dirname "$0")/.." && pwd)/kojo-guard.sh"
pass=0; fail=0
check() {  # expect(allow|deny) format(cursor|claude|raw) command
  local want="$1" fmt="$2" cmd="$3" input rc got
  case "$fmt" in
    cursor) input="$(jq -cn --arg c "$cmd" '{command:$c}')" ;;
    claude) input="$(jq -cn --arg c "$cmd" '{tool_input:{command:$c}}')" ;;
    raw)    input="$cmd" ;;
  esac
  printf '%s' "$input" | bash "$GUARD" >/dev/null 2>&1; rc=$?
  if [ "$rc" = 2 ]; then got=deny; elif [ "$rc" = 0 ]; then got=allow; else got="rc$rc"; fi
  if [ "$got" = "$want" ]; then pass=$((pass+1)); else fail=$((fail+1)); printf 'FAIL want %s got %s [%s] %s\n' "$want" "$got" "$fmt" "$cmd"; fi
}
for f in cursor claude; do
  check deny  $f 'gh pr merge 12 --squash'
  check deny  $f 'gh pr merge --auto 12'
  check deny  $f 'gh pr create --base main --title x'
  check deny  $f 'gh pr edit 3 -B=master'
  check deny  $f 'gh api -X PUT repos/o/r/pulls/3/merge'
  check deny  $f 'gh api graphql -f query="mutation{enablePullRequestAutoMerge(input:{})}"'
  check deny  $f 'gh release create v1.2.0'
  check deny  $f 'git tag v1.0.0'
  check deny  $f 'git push origin --tags'
  check deny  $f 'git push --force origin kojo/DESK-1-x'
  check deny  $f 'git push -f origin kojo/DESK-1-x'
  check deny  $f 'git push origin +kojo/DESK-1-x'
  check deny  $f 'git push origin main'
  check deny  $f 'git push -u origin staging'
  check deny  $f 'git push origin HEAD:refs/heads/staging'
  check deny  $f 'git push origin :staging'
  check deny  $f 'git push origin --delete staging'
  check deny  $f 'git -c credential.helper= push origin staging'
  check deny  $f 'git -C /tmp/repo push origin main'
  check deny  $f 'cd repo && git push origin main'
  check deny  $f 'git rebase origin/main'
  check deny  $f 'git merge --no-ff origin/main'
  check deny  $f 'npx prisma migrate deploy'
  check deny  $f 'supabase db push'
  check deny  $f 'bunx drizzle-kit migrate'
  check allow $f 'git push --force-with-lease origin kojo/DESK-12-fix-login'
  check allow $f 'git push -u origin kojo/DESK-12-fix-login'
  check allow $f 'git -c credential.helper= push origin kojo/oss-guardrails'
  check allow $f 'git push origin HEAD:kojo/DESK-12-fix-login'
  check allow $f 'git rebase origin/staging'
  check allow $f 'git tag -l'
  check allow $f 'git tag'
  check allow $f 'gh pr create --base staging --title x'
  check allow $f 'gh pr view 12 --json mergeable'
  check allow $f 'npx prisma migrate dev'
  check allow $f 'echo mainly staging-ish words'
  check allow $f 'ls -la'
done
check deny  raw 'not json but has gh pr merge 5'
check allow raw ''
printf 'guard tests: %d passed, %d failed\n' "$pass" "$fail"
[ "$fail" = 0 ]
