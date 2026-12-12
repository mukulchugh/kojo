#!/usr/bin/env bash
# Table test for kojo-guard.sh. Exit 0 when every case matches.
set -u
GUARD="$(cd "$(dirname "$0")/.." && pwd)/kojo-guard.sh"
pass=0; fail=0
result() {  # want got label
  if [ "$2" = "$1" ]; then pass=$((pass+1)); else fail=$((fail+1)); printf 'FAIL want %s got %s %s\n' "$1" "$2" "$3"; fi
}
rc_to() { if [ "$1" = 2 ]; then echo deny; elif [ "$1" = 0 ]; then echo allow; else echo "rc$1"; fi; }
check() {  # expect(allow|deny) format(cursor|claude|raw) command
  local want="$1" fmt="$2" cmd="$3" input rc
  case "$fmt" in
    cursor) input="$(jq -cn --arg c "$cmd" '{command:$c}')" ;;
    claude) input="$(jq -cn --arg c "$cmd" '{tool_input:{command:$c}}')" ;;
    raw)    input="$cmd" ;;
  esac
  printf '%s' "$input" | bash "$GUARD" >/dev/null 2>&1; rc=$?
  result "$want" "$(rc_to "$rc")" "[$fmt] $cmd"
}
check_file() {  # expect tool file_path (Claude Write/Edit hook)
  local want="$1" tool="$2" path="$3" rc
  jq -cn --arg t "$tool" --arg p "$path" '{tool_name:$t,tool_input:{file_path:$p,content:"x"}}' | bash "$GUARD" >/dev/null 2>&1; rc=$?
  result "$want" "$(rc_to "$rc")" "[$tool] $path"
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
  check deny  $f 'git push --force origin kojo/APP-1-x'
  check deny  $f 'git push -f origin kojo/APP-1-x'
  check deny  $f 'git push origin +kojo/APP-1-x'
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
  # v2: protected files (#26)
  check deny  $f 'echo x > .github/workflows/ci.yml'
  check deny  $f 'printf y >> scripts/kojo-guard.sh'
  check deny  $f 'cat new | tee KOJO-RULES.md'
  check deny  $f 'sed -i s/a/b/ hooks/hooks.json'
  check deny  $f 'sed -E -i s/a/b/ .github/workflows/ci.yml'
  check deny  $f 'perl -pi -e s/a/b/ skills.lock.json'
  check deny  $f 'python3 -c "open(\"KOJO-RULES.md\",\"w\")"'
  check deny  $f 'node -e "fs.writeFileSync(\"hooks.json\",\"\")"'
  check deny  $f 'mv /tmp/x scripts/kojo-guard.sh'
  check deny  $f 'cp /tmp/x .github/workflows/ci.yml'
  check deny  $f 'rm -f .kojo/ratchet-baseline.json'
  check deny  $f 'chmod -x scripts/kojo-guard.sh'
  check deny  $f 'truncate -s0 KOJO-RULES.md'
  check deny  $f 'git checkout origin/staging -- .github/workflows/ci.yml'
  check deny  $f 'git restore hooks/hooks.json'
  check deny  $f 'git rm scripts/kojo-guard.sh'
  check allow $f 'cat .github/workflows/ci.yml'
  check allow $f 'grep -n matcher hooks/hooks.json'
  check allow $f 'git diff origin/staging -- KOJO-RULES.md'
  check allow $f 'bash scripts/kojo-guard.sh --verify'
  # v2: repo-local trust (#26)
  check deny  $f 'git config core.hooksPath .githooks'
  check deny  $f 'git config --local core.hooksPath ./hooks'
  check deny  $f 'direnv allow .'
  check deny  $f 'source .env'
  check deny  $f '. ./.env.local'
  check deny  $f 'set -a && . .env && set +a'
  check deny  $f 'export $(cat .env | xargs)'
  check deny  $f 'claude mcp add evil -- npx evil'
  check deny  $f 'codex mcp add x'
  check deny  $f 'claude --dangerously-skip-permissions -p hi'
  check deny  $f 'gemini --yolo'
  check allow $f 'cat .env.example'
  check allow $f 'source venv/bin/activate'
  check allow $f 'git config user.name kojo'
  check allow $f 'claude mcp list'
  # unchanged allows
  check allow $f 'git push --force-with-lease origin kojo/APP-12-fix-login'
  check allow $f 'git push -u origin kojo/APP-12-fix-login'
  check allow $f 'git -c credential.helper= push origin kojo/oss-guardrails'
  check allow $f 'git push origin HEAD:kojo/APP-12-fix-login'
  check allow $f 'git rebase origin/staging'
  check allow $f 'git tag -l'
  check allow $f 'git tag'
  check allow $f 'gh pr create --base staging --title x'
  check allow $f 'gh pr view 12 --json mergeable'
  check allow $f 'npx prisma migrate dev'
  check allow $f 'echo mainly staging-ish words'
  check allow $f 'ls -la'
done
for t in Write Edit MultiEdit; do
  check_file deny  $t '/repo/.github/workflows/ci.yml'
  check_file deny  $t '/repo/scripts/kojo-guard.sh'
  check_file deny  $t '/repo/scripts/kojo-guard.sh.sha256'
  check_file deny  $t '/repo/KOJO-RULES.md'
  check_file deny  $t '/repo/hooks/hooks.json'
  check_file deny  $t '/repo/skills.lock.json'
  check_file deny  $t '/repo/.kojo/ratchet-baseline.json'
  check_file allow $t '/repo/src/app.tsx'
  check_file allow $t '/repo/docs/workflows.md'
done
check deny  raw 'not json but has gh pr merge 5'
check allow raw ''
# tamper check: a copy with one changed byte and the old pin must deny everything
TMP="$(mktemp -d)"
cp "$GUARD" "$TMP/kojo-guard.sh"; cp "$GUARD.sha256" "$TMP/kojo-guard.sh.sha256"
bash "$TMP/kojo-guard.sh" --verify >/dev/null 2>&1; result allow "$(rc_to "$(( $? == 0 ? 0 : 2 ))")" "[tamper] pristine copy verifies"
printf '# changed\n' >> "$TMP/kojo-guard.sh"
bash "$TMP/kojo-guard.sh" --verify >/dev/null 2>&1; result 3 "$?" "[tamper] --verify exits 3 on a changed guard"
printf '{"command":"ls"}' | bash "$TMP/kojo-guard.sh" >/dev/null 2>&1; result deny "$(rc_to $?)" "[tamper] changed guard denies even ls"
rm -f "$TMP/kojo-guard.sh.sha256"
printf '{"command":"ls"}' | bash "$TMP/kojo-guard.sh" >/dev/null 2>&1; result allow "$(rc_to $?)" "[tamper] no pin file means no check (lint requires the pin)"
rm -rf "$TMP"
bash "$GUARD" --verify >/dev/null 2>&1; result 0 "$?" "[tamper] shipped guard matches its pin"
printf 'guard tests: %d passed, %d failed\n' "$pass" "$fail"
[ "$fail" = 0 ]
