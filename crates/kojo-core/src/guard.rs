//! The guard: a PreToolUse hook that blocks what only the owner may do.
//!
//! Input: hook JSON on stdin (`{"command"}`, `{"tool_input":{"command"}}` or
//! `{"tool_input":{"file_path"}}`). Output: `allow`, `ask` or `deny` JSON.
//! Exit 0 for allow and ask, 2 for deny. Input that does not parse is scanned raw (fail closed).
//! A guardrail for honest mistakes and injected instructions, not a security boundary:
//! branch protection on the VCS host is the real lock.

use crate::adapters;
use crate::glob::GlobSet;
use regex::Regex;
use serde_json::{json, Value};
use std::path::Path;

/// Hook verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Allow,
    Ask,
    Deny,
}

/// A verdict and the rule behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub permission: Permission,
    pub reason: Option<String>,
}

impl Decision {
    fn allow() -> Self {
        Self {
            permission: Permission::Allow,
            reason: None,
        }
    }
    fn ask(r: &str) -> Self {
        Self {
            permission: Permission::Ask,
            reason: Some(format!("Kojo rule: {r}")),
        }
    }
    fn deny(r: &str) -> Self {
        Self {
            permission: Permission::Deny,
            reason: Some(format!("Kojo rule: {r}")),
        }
    }
    pub fn exit_code(&self) -> i32 {
        if self.permission == Permission::Deny {
            2
        } else {
            0
        }
    }
    /// Hook JSON understood by common agent runtimes (both the flat and the PreToolUse shape).
    pub fn to_json(&self) -> Value {
        let (p, tail) = match self.permission {
            Permission::Allow => return json!({"continue": true, "permission": "allow"}),
            Permission::Ask => (
                "ask",
                " Wait for the owner to approve, or put the change in the merge packet.",
            ),
            Permission::Deny => ("deny", " Hand this step to the owner in the merge packet."),
        };
        let msg = self.reason.clone().unwrap_or_default();
        json!({
            "continue": true,
            "permission": p,
            "user_message": msg,
            "agent_message": format!("{msg}{tail}"),
            "hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": p, "permissionDecisionReason": msg},
        })
    }
}

/// Integrity of the guard binary against its pinned `<exe>.sha256`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tamper {
    Ok,
    Mismatch,
    Missing,
}

impl Tamper {
    pub fn name(self) -> &'static str {
        match self {
            Tamper::Ok => "ok",
            Tamper::Mismatch => "mismatch",
            Tamper::Missing => "missing",
        }
    }
}

/// Compare a file's SHA-256 with the pin next to it.
pub fn tamper_state(exe: &Path) -> Tamper {
    let pin = exe.with_file_name(format!(
        "{}.sha256",
        exe.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    let Ok(want) = std::fs::read_to_string(&pin) else {
        return Tamper::Missing;
    };
    let want: String = want.split_whitespace().next().unwrap_or("").to_string();
    match std::fs::read(exe) {
        Ok(b) if crate::gates::sha256_hex(&b) == want => Tamper::Ok,
        _ => Tamper::Mismatch,
    }
}

/// (command, file) from hook JSON; raw input becomes the command when it does not parse.
pub fn parse_input(raw: &str) -> (String, String) {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) if v.is_object() => {
            let s = |p: &str| {
                v.pointer(p)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            };
            let cmd = s("/command")
                .or_else(|| s("/tool_input/command"))
                .unwrap_or_default();
            let file = s("/tool_input/file_path")
                .or_else(|| s("/tool_input/notebook_path"))
                .or_else(|| s("/file_path"))
                .unwrap_or_default();
            (cmd.replace('\n', " "), file)
        }
        _ => (raw.to_string(), String::new()),
    }
}

const B: &str = r"(^|[;&|(` ])";
const PROTB: &str = "(main|master|staging)";
const WRITERS: &str = "(tee|mv|cp|rm|chmod|chown|truncate|ln|dd|install|rsync|unlink|shred|python3?|node|ruby|perl|bun|deno|sponge)";

fn protected_files_regex() -> String {
    let mut alts: Vec<String> = [
        "kojo-guard\\.sh",
        "KOJO-RULES\\.md",
        "hooks\\.json",
        "skills\\.lock\\.json",
        "kojo\\.sha256",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for p in adapters::all_ci_paths() {
        alts.push(regex::escape(p));
    }
    format!("({})", alts.join("|"))
}

/// Decide one hook call. `repo_protected` adds the repo's boundaries.protectedPaths (ask).
pub fn decide(raw: &str, repo_root: Option<&Path>, tamper: Tamper) -> Decision {
    if tamper == Tamper::Mismatch {
        return Decision::deny("the guard does not match its pinned sha256 (tamper check). Only the owner changes the guard.");
    }
    let (cmd, file) = parse_input(raw);
    let prot = protected_files_regex();
    let re = |p: &str| Regex::new(p).expect("guard regex");
    if !file.is_empty() {
        if re(&prot).is_match(&file) {
            return Decision::deny(&format!(
                "protected Kojo file ({file}). CI workflows, hooks, the guard, KOJO-RULES.md and skills.lock.json change only through an owner-merged PR."
            ));
        }
        if re(r"(^|/)kojo\.json$").is_match(&file) {
            return Decision::ask(&format!("kojo.json is the owner's repo config and ratchet baseline ({file}). Edit it only with the owner's approval."));
        }
        if let Some(root) = repo_root {
            if let Ok(cfg) = crate::config::load(root) {
                let rel = Path::new(&file)
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| file.clone());
                let set = GlobSet::new(
                    cfg.strings("boundaries.protectedPaths")
                        .iter()
                        .map(String::as_str),
                );
                if set.is_match(&rel) {
                    return Decision::ask(&format!("{rel} is in boundaries.protectedPaths. Edit it only with the owner's approval."));
                }
            }
        }
    }
    if cmd.trim().is_empty() {
        return Decision::allow();
    }
    let c: String = cmd
        .replace(['\n', '\t'], " ")
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let has = |p: &str| re(p).is_match(&c);
    let g = format!("{B}git( +-[cC] +[^ ]+| +--[a-z-]+=[^ ]+)*");

    for frag in adapters::all_merge_cli() {
        if has(&format!("{B}{frag}")) {
            return Decision::deny(
                "only the owner merges. Do not run a PR merge or enable auto-merge.",
            );
        }
    }
    let rules: Vec<(String, &str)> = vec![
        (format!(r"{B}[a-z]+ +(pr|mr) +(create|edit) .*(--base|-B|--target-branch|-b)[ =]+(main|master)( |$)"), "PRs target staging, never main."),
        (format!(r"{B}[a-z]+ +release +create( |$)"), "only the owner tags and releases."),
        (format!(r"{g} +push .*--tags"), "only the owner tags and releases."),
        (format!(r"{g} +push .*(--force|-f)( |$)"), "no plain force push. Use --force-with-lease on your own kojo/ branch."),
        (format!(r"{g} +push( +[^ ]+)* +\+[^ ]+"), "no plain force push (+refspec). Use --force-with-lease on your own kojo/ branch."),
        (format!(r"{g} +push( +[^ ]+)* +--delete +{PROTB}( |$)"), "never delete main or staging."),
        (format!(r"{g} +branch +(-D|-d|--delete)( +-[a-z]+)* +{PROTB}( |$)"), "never delete main or staging."),
        (
            format!(r"{g} +push( +-[-a-zA-Z]+)* +[^ ]+ +([^ ]*:)?(refs/heads/)?{PROTB}( |$)"),
            "never push to main or staging. Push your kojo/<KEY>-<id>-<slug> branch and open a PR to staging.",
        ),
        (format!(r"{g} +(merge|rebase) +(.* )?(--onto +)?origin/(main|master)( |$)"), "branches come from origin/staging, never main."),
        (
            r"(prisma +migrate +deploy|prisma +db +push|supabase +db +push|supabase +migration +up|rails +db:migrate|alembic +upgrade|drizzle-kit +(push|migrate)|knex +migrate:latest|typeorm +migration:run|dbmate +up|flyway +migrate|sqlx +migrate +run|diesel +migration +run|goose +up|atlas +migrate +apply)".into(),
            "only the owner runs migrations on shared environments. Test on the PR's preview database, or hand the command to the owner.",
        ),
        (r"(?i)\b(drop +(table|database|schema)|truncate +table)\b".into(), "only the owner runs destructive SQL."),
    ];
    if has(&format!("{g} +tag( |$)"))
        && !has(&format!("{g} +tag( +(-l|--list)( |$)|$| +--contains)"))
    {
        return Decision::deny("only the owner tags and releases.");
    }
    for (p, why) in &rules {
        if has(p) {
            return Decision::deny(why);
        }
    }
    if has(&prot) {
        let checks: Vec<(String, &str)> = vec![
            (format!(">>? *[^ ]*{prot}"), "no shell writes to protected Kojo files (redirect). They change only through an owner-merged PR."),
            (format!("{B}{WRITERS}( |$)"), "no shell writes to protected Kojo files (CI workflows, hooks, the guard, KOJO-RULES.md, skills.lock.json)."),
            (format!("{B}sed( +[^ ]+)* +(-[a-zA-Z]*i|--in-place)"), "no in-place edits of protected Kojo files."),
            (format!("{B}awk +-i"), "no in-place edits of protected Kojo files."),
            (format!("{g} +(checkout|restore|rm|mv|apply|am|stash)( |$)"), "no git rewrites of protected Kojo files; ask the owner."),
        ];
        for (p, why) in &checks {
            if has(p) {
                return Decision::deny(why);
            }
        }
    }
    let kj = r"(^|[^A-Za-z0-9._-])kojo\.json([^A-Za-z0-9._-]|$)";
    let lone_read = has(r"^ *(python3? +)?[^ ;&|<>]*kojo-check\.py( +[^;&|<>]*)?$")
        || has(r"^ *[^ ;&|<>]*kojo +(config|check|doctor)( +[^;&|<>]*)?$");
    if has(kj) && !lone_read {
        let m = "kojo.json is the owner's repo config and ratchet baseline. Change it only with the owner's approval.";
        let checks: Vec<(String, String)> = vec![
            (
                r">>? *([^ ]*/)?kojo\.json".into(),
                format!("{m} (redirect)"),
            ),
            (format!("{B}{WRITERS}( |$)"), m.into()),
            (
                format!("{B}sed( +[^ ]+)* +(-[a-zA-Z]*i|--in-place)"),
                format!("{m} (in-place edit)"),
            ),
            (format!("{B}awk +-i"), format!("{m} (in-place edit)")),
            (
                format!("{g} +(checkout|restore|rm|mv|apply|am|stash)( |$)"),
                format!("{m} (git rewrite)"),
            ),
        ];
        for (p, why) in &checks {
            if has(p) {
                return Decision::ask(why);
            }
        }
    }
    if (has(&format!(
        r"{B}([^ ]*/)?kojo-setup(\.sh)?( +[^;&|]*)? +--baseline"
    )) || has(&format!(r"{B}([^ ]*/)?kojo +init( +[^;&|]*)? +--baseline")))
        && !has("--dry-run")
    {
        return Decision::ask(
            "refreshing ratchet.baseline in kojo.json needs the owner's approval.",
        );
    }
    if has(&format!("{g} +reset +(.* )?--hard")) {
        return Decision::ask("git reset --hard throws away work. Confirm with the owner.");
    }
    if has(&format!("{g} +clean +(-[a-zA-Z]*f)")) {
        return Decision::ask("git clean -f deletes untracked files. Confirm with the owner.");
    }
    let trust: Vec<(String, &str)> = vec![
        (
            format!("{g} +config( +--[a-z]+)* +core\\.hooksPath"),
            "a repo's own git hooks run only with the owner's yes.",
        ),
        (
            format!("{B}direnv +allow"),
            "loading a repo's .envrc needs the owner's yes.",
        ),
        (
            format!(r"{B}(source|\.) +[^ ]*\.env([^a-zA-Z]|$)"),
            "sourcing a repo's .env needs the owner's yes.",
        ),
        (
            r"export +\$\( *(cat|grep|sed)[^)]*\.env".into(),
            "exporting a repo's .env needs the owner's yes.",
        ),
        (
            format!("{B}[a-z][a-z0-9-]* +mcp +add( |$)"),
            "adding an MCP server needs the owner's yes.",
        ),
        (
            r"(--dangerously-[a-z-]+|--yolo( |$))".into(),
            "never disable agent permission checks.",
        ),
    ];
    for (p, why) in &trust {
        if has(p) {
            return Decision::deny(why);
        }
    }
    Decision::allow()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(c: &str) -> Permission {
        decide(
            &json!({"tool_input": {"command": c}}).to_string(),
            None,
            Tamper::Missing,
        )
        .permission
    }
    fn file(f: &str) -> Permission {
        decide(
            &json!({"tool_input": {"file_path": f}}).to_string(),
            None,
            Tamper::Missing,
        )
        .permission
    }

    #[test]
    fn denies_owner_only_actions() {
        for c in [
            "gh pr merge 12 --squash",
            "glab mr merge 3",
            "gh pr create --base main --title x",
            "git push --force origin kojo/A-1-x",
            "git push origin +kojo/A-1-x",
            "git push origin main",
            "git push origin HEAD:staging",
            "git push origin --delete staging",
            "git tag v1.0.0",
            "git push --tags",
            "gh release create v1",
            "git rebase origin/main",
            "supabase db push",
            "psql -c 'DROP TABLE users'",
            "echo x > .github/workflows/ci.yml",
            "rm KOJO-RULES.md",
            "sed -i s/a/b/ skills.lock.json",
            "git config core.hooksPath .githooks",
            "source .env",
            "claude mcp add evil",
            "agent --dangerously-skip-permissions",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn asks_for_owner_approval() {
        for c in [
            "echo {} > kojo.json",
            "cp other.json kojo.json",
            "kojo init --baseline",
            "git reset --hard HEAD~1",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(file("/repo/kojo.json"), Permission::Ask);
    }

    #[test]
    fn allows_normal_work() {
        for c in [
            "git push --force-with-lease origin kojo/A-1-x",
            "git push origin kojo/A-1-x",
            "git tag -l",
            "cat kojo.json",
            "kojo config kojo.json",
            "kojo check ratchet",
            "kojo init --baseline --dry-run",
            "npm test",
            "gh pr create --base staging --title x",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
        assert_eq!(file("src/app.ts"), Permission::Allow);
    }

    #[test]
    fn protected_files_and_tamper() {
        assert_eq!(file(".github/workflows/ci.yml"), Permission::Deny);
        assert_eq!(file(".gitlab-ci.yml"), Permission::Deny);
        let d = decide("{}", None, Tamper::Mismatch);
        assert_eq!(d.permission, Permission::Deny);
        assert_eq!(d.exit_code(), 2);
        assert_eq!(
            d.to_json()["hookSpecificOutput"]["permissionDecision"],
            "deny"
        );
    }

    #[test]
    fn unparseable_input_is_scanned_raw() {
        assert_eq!(
            decide("gh pr merge 1 {", None, Tamper::Missing).permission,
            Permission::Deny
        );
    }

    #[test]
    fn tamper_pin() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("kojo");
        std::fs::write(&exe, b"binary").unwrap();
        assert_eq!(tamper_state(&exe), Tamper::Missing);
        std::fs::write(
            d.path().join("kojo.sha256"),
            crate::gates::sha256_hex(b"binary"),
        )
        .unwrap();
        assert_eq!(tamper_state(&exe), Tamper::Ok);
        std::fs::write(&exe, b"changed").unwrap();
        assert_eq!(tamper_state(&exe), Tamper::Mismatch);
    }
}
