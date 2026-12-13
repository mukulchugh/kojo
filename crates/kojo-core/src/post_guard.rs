//! The after-command check. The guard predicts writers from command text, and text can always
//! hide one more writer (an encoded patch name, an archive, a recursive copy). So before each
//! command the PreToolUse step snapshots every protected path, and after it the PostToolUse
//! step (kojo guard --post) compares, restores exactly the protected paths the command
//! changed, and fails closed. Files outside the protected set are never touched.

use crate::git::{git, git_line, git_ok};
use crate::guard::ProtectedSet;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Agent settings that are often git-ignored, so git status alone would miss them.
const FIXED_WORKTREE: [&str; 3] = [
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".cursor/hooks.json",
];
const GITDIR: &str = "@gitdir/";

#[derive(Serialize, Deserialize, Default)]
struct Snapshot {
    head: String,
    asked: bool,
    files: BTreeMap<String, Entry>,
    config: Vec<String>,
}

/// One path: its worktree blob (None when absent) and its index line (empty when absent).
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Default, Debug)]
struct Entry {
    wt: Option<String>,
    idx: String,
}

/// What the after-check found.
#[derive(Debug, Default)]
pub struct After {
    /// Protected paths the command changed.
    pub changed: Vec<String>,
    /// Paths put back to their state before the command.
    pub restored: Vec<String>,
    /// Why the check could not decide or restore (fails closed).
    pub problems: Vec<String>,
}

impl After {
    pub fn clean(&self) -> bool {
        self.changed.is_empty() && self.problems.is_empty()
    }
    pub fn exit_code(&self) -> i32 {
        if self.clean() {
            0
        } else {
            2
        }
    }
    pub fn message(&self) -> String {
        let mut m = String::from("Kojo rule: this command changed protected paths");
        if !self.changed.is_empty() {
            m.push_str(&format!(" ({})", self.changed.join(", ")));
        }
        if !self.restored.is_empty() {
            m.push_str(&format!(
                ". Restored to their state before the command: {}",
                self.restored.join(", ")
            ));
        }
        if !self.problems.is_empty() {
            m.push_str(&format!(". {}", self.problems.join(". ")));
        }
        m.push_str(
            ". Protected files change only in an owner PR. Put the change in the merge packet.",
        );
        m
    }
    /// PostToolUse hook JSON: block with the reason.
    pub fn to_json(&self) -> Value {
        if self.clean() {
            return json!({"continue": true});
        }
        let msg = self.message();
        json!({
            "continue": true,
            "decision": "block",
            "reason": msg,
            "user_message": msg,
            "agent_message": msg,
            "hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": msg},
        })
    }
}

fn run_bytes(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

fn gitdir(root: &Path) -> PathBuf {
    let d = git_line(root, &["rev-parse", "--git-common-dir"]);
    let p = PathBuf::from(if d.is_empty() { ".git".to_string() } else { d });
    if p.is_absolute() {
        p
    } else {
        root.join(p)
    }
}

fn state_file(root: &Path, raw: &str) -> PathBuf {
    let id = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| {
            v.get("tool_use_id")
                .or_else(|| v.get("toolUseId"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "last".into());
    let id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(80)
        .collect();
    let id = if id.is_empty() {
        "last".to_string()
    } else {
        id
    };
    gitdir(root).join("kojo-guard").join(format!("{id}.json"))
}

/// Dirty or untracked worktree paths in the protected set.
fn dirty_protected(root: &Path, prot: &ProtectedSet) -> Result<Vec<String>, String> {
    let out = git(
        root,
        &[
            "-c",
            "core.quotepath=off",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ],
    )?;
    Ok(out
        .split('\0')
        .filter(|e| e.len() > 3)
        .map(|e| e[3..].to_string())
        .filter(|p| prot.hit(p).is_some())
        .collect())
}

fn abs_of(root: &Path, gd: &Path, key: &str) -> PathBuf {
    match key.strip_prefix(GITDIR) {
        Some(k) => gd.join(k),
        None => root.join(key),
    }
}

fn gitdir_keys(gd: &Path) -> Vec<String> {
    let mut v = vec![format!("{GITDIR}config")];
    if let Ok(rd) = std::fs::read_dir(gd.join("hooks")) {
        for e in rd.flatten() {
            if e.path().is_file() {
                v.push(format!("{GITDIR}hooks/{}", e.file_name().to_string_lossy()));
            }
        }
    }
    v
}

fn entry_now(root: &Path, gd: &Path, key: &str) -> Entry {
    let abs = abs_of(root, gd, key);
    let wt = match std::fs::symlink_metadata(&abs) {
        Err(_) => None,
        Ok(m) if m.is_dir() => Some("dir".to_string()),
        Ok(_) => {
            let a = abs.to_string_lossy().to_string();
            Some(
                git(root, &["hash-object", "-w", "--no-filters", "--", &a])
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|_| "unreadable".to_string()),
            )
        }
    };
    let idx = if key.starts_with(GITDIR) {
        String::new()
    } else {
        git_line(root, &["--literal-pathspecs", "ls-files", "-s", "--", key])
    };
    Entry { wt, idx }
}

/// Local git config other than branch and remote tracking: hooksPath, fsmonitor, aliases,
/// filters and the like can each run code or hide a change.
fn risky_config(root: &Path) -> Vec<String> {
    git(root, &["config", "--local", "--list"])
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            let k = l.to_ascii_lowercase();
            !(k.starts_with("branch.") || k.starts_with("remote."))
        })
        .map(str::to_string)
        .collect()
}

/// PreToolUse: record the protected paths before the command runs.
pub fn snapshot(raw: &str, root: &Path, asked: bool) -> Result<(), String> {
    let prot = ProtectedSet::new(root);
    let gd = gitdir(root);
    let mut keys: BTreeSet<String> = dirty_protected(root, &prot)?.into_iter().collect();
    keys.extend(FIXED_WORKTREE.iter().map(|s| s.to_string()));
    keys.extend(gitdir_keys(&gd));
    let files = keys
        .into_iter()
        .map(|k| {
            let e = entry_now(root, &gd, &k);
            (k, e)
        })
        .collect();
    let snap = Snapshot {
        head: git_line(root, &["rev-parse", "--verify", "-q", "HEAD"]),
        asked,
        files,
        config: risky_config(root),
    };
    let f = state_file(root, raw);
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // Snapshots whose after-step never ran are dropped after a day.
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let old = e
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d.as_secs() > 86_400);
                if old {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    let body = serde_json::to_string(&snap).map_err(|e| e.to_string())?;
    std::fs::write(&f, body).map_err(|e| e.to_string())
}

fn write_blob(root: &Path, abs: &Path, sha: &str) -> Result<(), String> {
    let bytes = run_bytes(root, &["cat-file", "blob", sha]).ok_or("the saved copy is gone")?;
    if let Some(d) = abs.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let existed = abs.exists();
    std::fs::write(abs, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if !existed && abs.to_string_lossy().contains("/hooks/") {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(abs, std::fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(())
}

fn remove(abs: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(abs) {
        Ok(m) if m.is_dir() => Err(format!("{} is now a folder; not deleted", abs.display())),
        Ok(_) => std::fs::remove_file(abs).map_err(|e| e.to_string()),
        Err(_) => Ok(()),
    }
}

/// Put one worktree path back to its version in the given revision (index and worktree), or
/// remove it when that revision does not have it.
fn restore_from(root: &Path, rev: &str, key: &str) -> Result<(), String> {
    let spec = format!("{rev}:{key}");
    if git_ok(root, &["cat-file", "-e", &spec]) {
        let src = format!("--source={rev}");
        git(
            root,
            &[
                "--literal-pathspecs",
                "restore",
                &src,
                "--staged",
                "--worktree",
                "--",
                key,
            ],
        )
        .map(|_| ())
    } else {
        git(
            root,
            &[
                "--literal-pathspecs",
                "rm",
                "-q",
                "--cached",
                "--ignore-unmatch",
                "--",
                key,
            ],
        )?;
        remove(&root.join(key))
    }
}

fn restore_entry(
    root: &Path,
    gd: &Path,
    key: &str,
    pre: &Entry,
    now: &Entry,
) -> Result<(), String> {
    let abs = abs_of(root, gd, key);
    if pre.wt != now.wt {
        match pre.wt.as_deref() {
            Some("dir") | Some("unreadable") => {
                return Err(format!(
                    "{key} was not a readable file before; not restored"
                ))
            }
            Some(sha) => write_blob(root, &abs, sha)?,
            None => remove(&abs)?,
        }
    }
    if !key.starts_with(GITDIR) && pre.idx != now.idx {
        if pre.idx.is_empty() {
            git(
                root,
                &[
                    "--literal-pathspecs",
                    "rm",
                    "-q",
                    "--cached",
                    "--ignore-unmatch",
                    "--",
                    key,
                ],
            )?;
        } else {
            let (meta, _) = pre.idx.split_once('\t').ok_or("bad index line")?;
            let mut f = meta.split_whitespace();
            let (mode, sha) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
            let info = format!("{mode},{sha},{key}");
            git(root, &["update-index", "--add", "--cacheinfo", &info])?;
        }
    }
    Ok(())
}

/// PostToolUse: compare against the snapshot, restore what the command changed, fail closed.
pub fn check(raw: &str, root: &Path) -> After {
    let mut a = After::default();
    let prot = ProtectedSet::new(root);
    let gd = gitdir(root);
    let f = state_file(root, raw);
    let snap: Option<Snapshot> = std::fs::read_to_string(&f)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let _ = std::fs::remove_file(&f);
    let now_dirty = match dirty_protected(root, &prot) {
        Ok(d) => d,
        Err(e) => {
            a.problems
                .push(format!("git status failed ({e}), so the check cannot run"));
            return a;
        }
    };
    let Some(snap) = snap else {
        // No before-state: nothing can be told apart or restored safely.
        if !now_dirty.is_empty() {
            a.changed = now_dirty;
            a.problems.push("no before-command snapshot was found (is the PreToolUse step wired to kojo guard?), so nothing was restored".into());
        }
        return a;
    };
    if snap.asked {
        // The owner approved this exact command.
        return a;
    }
    let config_key = format!("{GITDIR}config");
    let mut keys: BTreeSet<String> = snap.files.keys().cloned().collect();
    keys.extend(now_dirty.iter().cloned());
    keys.extend(gitdir_keys(&gd));
    for key in keys {
        if key == config_key {
            continue;
        }
        let now = entry_now(root, &gd, &key);
        let res = match snap.files.get(&key) {
            Some(pre) if *pre != now => Some(restore_entry(root, &gd, &key, pre, &now)),
            Some(_) => None,
            None if key.starts_with(GITDIR) => {
                Some(restore_entry(root, &gd, &key, &Entry::default(), &now))
            }
            None if now_dirty.contains(&key) => Some(restore_from(root, "HEAD", &key)),
            None => None,
        };
        if let Some(r) = res {
            a.changed.push(key.clone());
            match r {
                Ok(()) => a.restored.push(key),
                Err(e) => a.problems.push(format!("could not restore {key}: {e}")),
            }
        }
    }
    if risky_config(root) != snap.config {
        a.changed.push(config_key.clone());
        let res = match snap.files.get(&config_key).and_then(|e| e.wt.clone()) {
            Some(sha) => write_blob(root, &gd.join("config"), &sha),
            None => Err("no saved copy".into()),
        };
        match res {
            Ok(()) => a.restored.push(config_key),
            Err(e) => a
                .problems
                .push(format!("could not restore the git config: {e}")),
        }
    }
    // New local commits (on no remote) that touch protected paths: history is left alone, and
    // the paths are put back in the index and worktree so the next commit undoes them.
    let head = git_line(root, &["rev-parse", "--verify", "-q", "HEAD"]);
    if !snap.head.is_empty() && head != snap.head {
        let range = format!("{}..HEAD", snap.head);
        let commits = git(root, &["rev-list", &range, "--not", "--remotes"]).unwrap_or_default();
        let mut hit: BTreeSet<String> = BTreeSet::new();
        for c in commits.lines().filter(|l| !l.is_empty()) {
            let names = git(
                root,
                &[
                    "-c",
                    "core.quotepath=off",
                    "diff-tree",
                    "--no-commit-id",
                    "--name-only",
                    "-r",
                    "-z",
                    "--root",
                    c,
                ],
            )
            .unwrap_or_default();
            hit.extend(
                names
                    .split('\0')
                    .filter(|p| !p.is_empty() && prot.hit(p).is_some())
                    .map(str::to_string),
            );
        }
        let committed = !hit.is_empty();
        for p in hit {
            a.changed.push(format!("{p} (committed)"));
            match restore_from(root, &snap.head, &p) {
                Ok(()) => a.restored.push(p),
                Err(e) => a.problems.push(format!("could not restore {p}: {e}")),
            }
        }
        if committed {
            a.problems.push(
                "a new local commit touches a protected path; the owner drops or reverts it".into(),
            );
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(root: &Path, args: &[&str]) {
        let o = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    fn put(root: &Path, p: &str, s: &str) {
        let f = root.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, s).unwrap();
    }
    fn get(root: &Path, p: &str) -> Option<String> {
        std::fs::read_to_string(root.join(p)).ok()
    }
    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        sh(r, &["init", "-q", "-b", "staging"]);
        put(r, ".github/workflows/ci.yml", "ci: 1\n");
        put(r, "README.md", "hi\n");
        sh(r, &["add", "."]);
        sh(r, &["commit", "-q", "-m", "init"]);
        d
    }
    const RAW: &str = r#"{"tool_use_id":"t1","tool_input":{"command":"x"}}"#;

    #[test]
    fn a_changed_or_new_protected_file_is_restored_and_nothing_else_is_touched() {
        let d = repo();
        let r = d.path();
        snapshot(RAW, r, false).unwrap();
        put(r, ".github/workflows/ci.yml", "ci: evil\n");
        put(r, ".github/workflows/new.yml", "x\n");
        put(r, "README.md", "edited\n");
        put(r, "src/new.rs", "x\n");
        let a = check(RAW, r);
        assert!(!a.clean());
        assert_eq!(a.exit_code(), 2);
        assert!(
            a.changed.iter().any(|p| p == ".github/workflows/ci.yml"),
            "{a:?}"
        );
        assert!(
            a.changed.iter().any(|p| p == ".github/workflows/new.yml"),
            "{a:?}"
        );
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: 1\n")
        );
        assert_eq!(get(r, ".github/workflows/new.yml"), None);
        assert_eq!(
            get(r, "README.md").as_deref(),
            Some("edited\n"),
            "outside the set: untouched"
        );
        assert_eq!(
            get(r, "src/new.rs").as_deref(),
            Some("x\n"),
            "outside the set: untouched"
        );
        assert!(a.to_json()["decision"] == "block");
    }

    #[test]
    fn an_owner_edit_from_before_the_command_is_kept() {
        let d = repo();
        let r = d.path();
        put(r, ".github/workflows/ci.yml", "ci: owner\n");
        snapshot(RAW, r, false).unwrap();
        put(r, ".github/workflows/ci.yml", "ci: agent\n");
        let a = check(RAW, r);
        assert!(!a.clean());
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: owner\n")
        );
        // Unchanged since the snapshot: clean, and the owner's edit stays.
        snapshot(RAW, r, false).unwrap();
        assert!(check(RAW, r).clean());
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: owner\n")
        );
    }

    #[test]
    fn staged_deleted_hooks_and_config_changes_are_restored() {
        let d = repo();
        let r = d.path();
        snapshot(RAW, r, false).unwrap();
        put(r, ".github/workflows/staged.yml", "x\n");
        sh(r, &["add", ".github/workflows/staged.yml"]);
        std::fs::remove_file(r.join(".github/workflows/ci.yml")).unwrap();
        put(r, ".git/hooks/pre-commit", "#!/bin/sh\n");
        sh(r, &["config", "core.hooksPath", "/tmp/h"]);
        let a = check(RAW, r);
        assert!(!a.clean(), "{a:?}");
        assert_eq!(get(r, ".github/workflows/staged.yml"), None);
        assert_eq!(
            crate::git::git_line(r, &["ls-files", "--", ".github/workflows/staged.yml"]),
            ""
        );
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: 1\n")
        );
        assert_eq!(get(r, ".git/hooks/pre-commit"), None);
        assert_eq!(
            crate::git::git_line(r, &["config", "--get", "core.hooksPath"]),
            ""
        );
        assert!(a.problems.is_empty(), "{a:?}");
    }

    #[test]
    fn a_new_local_commit_of_a_protected_file_is_caught() {
        let d = repo();
        let r = d.path();
        snapshot(RAW, r, false).unwrap();
        put(r, ".github/workflows/ci.yml", "ci: evil\n");
        sh(r, &["commit", "-q", "-am", "evil"]);
        let a = check(RAW, r);
        assert!(!a.clean());
        assert!(a.changed.iter().any(|p| p.contains("committed")), "{a:?}");
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: 1\n")
        );
    }

    #[test]
    fn asked_commands_and_untouched_runs_are_clean_and_no_snapshot_fails_closed() {
        let d = repo();
        let r = d.path();
        snapshot(RAW, r, false).unwrap();
        put(r, "README.md", "edited\n");
        assert!(check(RAW, r).clean());
        snapshot(RAW, r, true).unwrap();
        put(r, ".github/workflows/ci.yml", "ci: approved\n");
        assert!(check(RAW, r).clean(), "the owner approved this command");
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: approved\n")
        );
        // No snapshot (the before-step never ran): blocked, nothing restored.
        let a = check(RAW, r);
        assert!(!a.clean());
        assert!(!a.problems.is_empty());
        assert_eq!(
            get(r, ".github/workflows/ci.yml").as_deref(),
            Some("ci: approved\n")
        );
    }
}
