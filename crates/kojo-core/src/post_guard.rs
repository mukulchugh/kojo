//! The after-command check. The guard predicts writers from command text, and text can always
//! hide one more writer (an encoded patch name, an archive, a build script). So before each
//! command the PreToolUse step (kojo guard) records every protected path, read straight from
//! disk, plus the git dir's hooks, info, alternates, modules and config, and every ref. After
//! the command the PostToolUse step (kojo guard --post) compares, restores exactly the protected
//! paths the command changed, checks every new commit (pushed or not) and every moved ref, and
//! fails closed. Files outside the protected set are never touched.
//!
//! The snapshot lives outside the repo in a per-user state dir and is signed with an HMAC key
//! kept in that dir. An agent running as the same OS user can still read that key: this raises
//! the bar, it is not a boundary. Branch protection on the remote is the real boundary.

use crate::git::{git, git_line, git_ok};
use crate::guard::ProtectedSet;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const GITDIR: &str = "@gitdir/";
const CONFIG_KEY: &str = "@gitdir/config";
const MAX_FILES: usize = 5000;

#[derive(Serialize, Deserialize, Default, Clone)]
struct Snapshot {
    version: u32,
    root: String,
    head: String,
    refs: BTreeMap<String, String>,
    files: BTreeMap<String, Entry>,
    config: Vec<String>,
    globs: Vec<String>,
    pids: Vec<u32>,
    lingering: Vec<u32>,
}

/// One path: its content hash read from disk (None when absent) and its index line ("TAG mode
/// sha stage", empty when untracked).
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
    /// Why the check could not decide or restore, or what it cannot undo (fails closed).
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
    pub fn problem(msg: impl Into<String>) -> Self {
        Self {
            problems: vec![msg.into()],
            ..Self::default()
        }
    }
    pub fn message(&self) -> String {
        let mut m = String::from("Kojo rule: the after-command check failed");
        if !self.changed.is_empty() {
            m.push_str(&format!(
                ". Protected paths changed: {}",
                self.changed.join(", ")
            ));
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

// ---------- state dir, key, signed files ----------

/// Per-user state dir: KOJO_STATE_DIR, else XDG_STATE_HOME/kojo/guard, else
/// ~/.local/state/kojo/guard. Never inside the repo.
pub fn state_root() -> PathBuf {
    if let Some(d) = std::env::var_os("KOJO_STATE_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("XDG_STATE_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(d).join("kojo").join("guard");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".local").join("state").join("kojo").join("guard")
}

fn mkdir_private(d: &Path) -> Result<(), String> {
    std::fs::create_dir_all(d).map_err(|e| format!("cannot create {}: {e}", d.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn key(state: &Path) -> Result<Vec<u8>, String> {
    let f = state.join("key");
    if let Ok(k) = std::fs::read(&f) {
        if k.len() >= 32 {
            return Ok(k);
        }
    }
    mkdir_private(state)?;
    let mut k = vec![0u8; 32];
    let random = std::fs::File::open("/dev/urandom")
        .and_then(|mut u| std::io::Read::read_exact(&mut u, &mut k))
        .is_ok();
    if !random {
        let seed = format!(
            "{:?}{}{:p}",
            std::time::SystemTime::now(),
            std::process::id(),
            &k
        );
        k = Sha256::digest(seed.as_bytes()).to_vec();
    }
    std::fs::write(&f, &k).map_err(|e| format!("cannot write the guard key: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600));
    }
    Ok(k)
}

fn hmac(key: &[u8], msg: &[u8]) -> String {
    let mut k = if key.len() > 64 {
        Sha256::digest(key).to_vec()
    } else {
        key.to_vec()
    };
    k.resize(64, 0);
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let inner = Sha256::new()
        .chain_update(&ipad)
        .chain_update(msg)
        .finalize();
    hex::encode(
        Sha256::new()
            .chain_update(&opad)
            .chain_update(inner)
            .finalize(),
    )
}

fn repo_dir(state: &Path, root: &Path) -> PathBuf {
    let canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let h = hex::encode(Sha256::digest(canon.to_string_lossy().as_bytes()));
    state.join(&h[..16])
}

fn write_signed(state: &Path, file: &Path, snap: &Snapshot) -> Result<(), String> {
    let k = key(state)?;
    let body = serde_json::to_string(snap).map_err(|e| e.to_string())?;
    let mac = hmac(&k, body.as_bytes());
    if let Some(d) = file.parent() {
        mkdir_private(d)?;
    }
    std::fs::write(file, json!({"mac": mac, "body": body}).to_string())
        .map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// Ok(None) when the file is absent, Err when it is present but forged or unreadable.
fn read_signed(state: &Path, file: &Path) -> Result<Option<Snapshot>, String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Ok(None);
    };
    let k = key(state)?;
    let v: Value = serde_json::from_str(&text).map_err(|_| "the snapshot is not JSON")?;
    let (Some(mac), Some(body)) = (v["mac"].as_str(), v["body"].as_str()) else {
        return Err("the snapshot has no signature".into());
    };
    if hmac(&k, body.as_bytes()) != mac {
        return Err("the snapshot signature does not match (edited or forged)".into());
    }
    serde_json::from_str(body)
        .map(Some)
        .map_err(|_| "the snapshot body is unreadable".into())
}

fn step_id(raw: &str) -> String {
    let id = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| {
            v.get("tool_use_id")
                .or_else(|| v.get("toolUseId"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "last-step".into());
    let id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(80)
        .collect();
    if id.is_empty() {
        "last-step".into()
    } else {
        id
    }
}

// ---------- capture ----------

fn gitdir(root: &Path) -> PathBuf {
    let d = git_line(root, &["rev-parse", "--git-common-dir"]);
    let p = PathBuf::from(if d.is_empty() { ".git".to_string() } else { d });
    if p.is_absolute() {
        p
    } else {
        root.join(p)
    }
}

/// boundaries.protectedPaths from HEAD:kojo.json (a command cannot edit HEAD in place).
fn head_globs(root: &Path) -> Vec<String> {
    git(root, &["show", "HEAD:kojo.json"])
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v.pointer("/boundaries/protectedPaths")
                .and_then(Value::as_array)
                .cloned()
        })
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn index_lines(root: &Path) -> BTreeMap<String, String> {
    git(
        root,
        &["-c", "core.quotepath=off", "ls-files", "-s", "-v", "-z"],
    )
    .unwrap_or_default()
    .split('\0')
    .filter_map(|e| {
        e.split_once('\t')
            .map(|(m, p)| (p.to_string(), m.to_string()))
    })
    .collect()
}

fn walk_files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for e in walkdir::WalkDir::new(dir)
        .follow_links(false)
        .max_depth(8)
        .into_iter()
        .flatten()
    {
        if out.len() >= MAX_FILES {
            return;
        }
        if !e.file_type().is_dir() {
            if let Ok(rel) = e.path().strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

/// Every protected worktree path, from the index, from untracked files, and straight from disk
/// under the protected roots (so --skip-worktree, ignore rules and status tricks do not hide one).
fn protected_keys(
    root: &Path,
    prot: &ProtectedSet,
    idx: &BTreeMap<String, String>,
) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = idx
        .keys()
        .filter(|p| prot.hit(p).is_some())
        .cloned()
        .collect();
    if let Ok(out) = git(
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
    ) {
        keys.extend(
            out.split('\0')
                .filter(|e| e.len() > 3)
                .map(|e| e[3..].to_string())
                .filter(|p| prot.hit(p).is_some()),
        );
    }
    let roots = prot.roots();
    let firsts: BTreeSet<String> = roots
        .iter()
        .map(|r| r.split('/').next().unwrap_or("").to_string())
        .collect();
    let mut disk = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name == ".git" || !firsts.contains(&name.to_ascii_lowercase()) {
                continue;
            }
            let p = e.path();
            if p.is_dir() && name.starts_with('.') {
                walk_files(&p, root, &mut disk);
            } else if p.is_dir() {
                // A plain folder (docs/) is only listed one level for its protected files.
                if let Ok(sub) = std::fs::read_dir(&p) {
                    for s in sub.flatten() {
                        if let Ok(rel) = s.path().strip_prefix(root) {
                            disk.push(rel.to_string_lossy().replace('\\', "/"));
                        }
                    }
                }
            } else {
                disk.push(name);
            }
        }
    }
    keys.extend(disk.into_iter().filter(|p| prot.hit(p).is_some()));
    keys
}

/// Git dir files that change what git runs or sees: hooks, info/*, alternates, modules, config.
fn gitdir_keys(gd: &Path) -> BTreeSet<String> {
    let mut v = Vec::new();
    for sub in ["hooks", "info", "modules"] {
        let d = gd.join(sub);
        if d.is_dir() {
            walk_files(&d, gd, &mut v);
        }
    }
    let mut keys: BTreeSet<String> = v
        .into_iter()
        .filter(|p| {
            !p.starts_with("modules/")
                || p.ends_with("/config")
                || p.contains("/hooks/")
                || p.contains("/info/")
        })
        .map(|p| format!("{GITDIR}{p}"))
        .collect();
    for f in [
        "objects/info/alternates",
        "objects/info/http-alternates",
        "config",
    ] {
        if gd.join(f).exists() || f == "config" {
            keys.insert(format!("{GITDIR}{f}"));
        }
    }
    keys
}

fn abs_of(root: &Path, gd: &Path, key: &str) -> PathBuf {
    match key.strip_prefix(GITDIR) {
        Some(k) => gd.join(k),
        None => root.join(key),
    }
}

fn read_entry(abs: &Path, blobs: &Path, idx: Option<&String>) -> Entry {
    let wt = match std::fs::symlink_metadata(abs) {
        Err(_) => None,
        Ok(m) if m.is_dir() => Some("dir".to_string()),
        Ok(_) => match std::fs::read(abs) {
            Ok(bytes) => {
                let h = hex::encode(Sha256::digest(&bytes));
                let b = blobs.join(&h);
                if !b.exists() {
                    let _ = std::fs::create_dir_all(blobs);
                    let _ = std::fs::write(&b, &bytes);
                }
                Some(h)
            }
            Err(_) => Some("unreadable".to_string()),
        },
    };
    Entry {
        wt,
        idx: idx.cloned().unwrap_or_default(),
    }
}

/// Local git config except the four tracking keys a normal push or remote add writes
/// (remote.*.url, remote.*.fetch, branch.*.remote, branch.*.merge).
fn risky_config(root: &Path) -> Vec<String> {
    git(root, &["config", "--local", "--list"])
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            let k = l.split('=').next().unwrap_or("").to_ascii_lowercase();
            !((k.starts_with("remote.") && (k.ends_with(".url") || k.ends_with(".fetch")))
                || (k.starts_with("branch.") && (k.ends_with(".remote") || k.ends_with(".merge"))))
        })
        .map(str::to_string)
        .collect()
}

fn refs(root: &Path) -> BTreeMap<String, String> {
    git(root, &["for-each-ref", "--format=%(refname) %(objectname)"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            l.split_once(' ')
                .map(|(r, o)| (r.to_string(), o.to_string()))
        })
        .collect()
}

fn capture(root: &Path, globs: &[String], blobs: &Path) -> Snapshot {
    let prot = ProtectedSet::with_globs(root, globs);
    let gd = gitdir(root);
    let idx = index_lines(root);
    let mut files = BTreeMap::new();
    for k in protected_keys(root, &prot, &idx) {
        let e = read_entry(&abs_of(root, &gd, &k), blobs, idx.get(&k));
        files.insert(k, e);
    }
    for k in gitdir_keys(&gd) {
        let e = read_entry(&abs_of(root, &gd, &k), blobs, None);
        files.insert(k, e);
    }
    Snapshot {
        version: 2,
        root: root.to_string_lossy().to_string(),
        head: git_line(root, &["rev-parse", "--verify", "-q", "HEAD"]),
        refs: refs(root),
        files,
        config: risky_config(root),
        globs: globs.to_vec(),
        pids: procs::in_repo(root).into_iter().map(|p| p.pid).collect(),
        lingering: Vec::new(),
    }
}

// ---------- processes (Linux /proc; elsewhere nothing is detected) ----------

mod procs {
    use std::path::Path;

    pub struct Proc {
        pub pid: u32,
        pub comm: String,
        pub idle_shell: bool,
    }

    #[cfg(target_os = "linux")]
    pub fn in_repo(root: &Path) -> Vec<Proc> {
        let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let mut all: Vec<(u32, u32, String, bool)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir("/proc") {
            for e in rd.flatten() {
                let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
                    continue;
                };
                let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
                let ppid = stat
                    .rsplit_once(')')
                    .and_then(|(_, r)| r.split_whitespace().nth(1))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let comm = std::fs::read_to_string(e.path().join("comm"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let inside = std::fs::read_link(e.path().join("cwd"))
                    .map(|c| c.starts_with(&root))
                    .unwrap_or(false);
                all.push((pid, ppid, comm, inside));
            }
        }
        let mut skip = std::collections::BTreeSet::new();
        let mut cur = std::process::id();
        while cur > 1 && skip.insert(cur) {
            cur = all.iter().find(|p| p.0 == cur).map(|p| p.1).unwrap_or(0);
        }
        all.iter()
            .filter(|p| p.3 && !skip.contains(&p.0))
            .map(|p| {
                let has_child = all.iter().any(|c| c.1 == p.0);
                let shell = matches!(p.2.as_str(), "bash" | "sh" | "zsh" | "dash" | "fish");
                Proc {
                    pid: p.0,
                    comm: p.2.clone(),
                    idle_shell: shell && !has_child,
                }
            })
            .collect()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn in_repo(_root: &Path) -> Vec<Proc> {
        Vec::new()
    }
}

// ---------- compare and restore ----------

fn write_from_blob(blobs: &Path, abs: &Path, sha: &str) -> Result<(), String> {
    let bytes = std::fs::read(blobs.join(sha)).map_err(|_| "the saved copy is gone".to_string())?;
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
    blobs: &Path,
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
            Some(sha) => write_from_blob(blobs, &abs, sha)?,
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
            let f: Vec<&str> = pre.idx.split_whitespace().collect();
            let tag = f.first().copied().unwrap_or("H");
            let mode = f.get(1).copied().unwrap_or("");
            let sha = f.get(2).copied().unwrap_or("");
            let info = format!("{mode},{sha},{key}");
            git(root, &["update-index", "--add", "--cacheinfo", &info])?;
            let skip = if tag == "S" {
                "--skip-worktree"
            } else {
                "--no-skip-worktree"
            };
            let assume = if tag.chars().all(|c| c.is_ascii_lowercase()) {
                "--assume-unchanged"
            } else {
                "--no-assume-unchanged"
            };
            git(
                root,
                &[
                    "--literal-pathspecs",
                    "update-index",
                    skip,
                    assume,
                    "--",
                    key,
                ],
            )?;
        }
    }
    Ok(())
}

fn approved(named: &[String], key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    named
        .iter()
        .any(|n| k == *n || k.starts_with(&format!("{n}/")))
}

fn rev_list_new(root: &Path, tips: &[String], olds: &[String]) -> Vec<String> {
    if tips.is_empty() {
        return Vec::new();
    }
    let mut args: Vec<String> = vec!["rev-list".into()];
    args.extend(tips.iter().cloned());
    if !olds.is_empty() {
        args.push("--not".into());
        args.extend(olds.iter().cloned());
    }
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    git(root, &argv)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn commit_hits(root: &Path, prot: &ProtectedSet, c: &str) -> Vec<String> {
    git(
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
    .unwrap_or_default()
    .split('\0')
    .filter(|p| !p.is_empty() && prot.hit(p).is_some())
    .map(str::to_string)
    .collect()
}

fn olds_of(s: &Snapshot) -> Vec<String> {
    let mut v: Vec<String> = s.refs.values().cloned().collect();
    if !s.head.is_empty() {
        v.push(s.head.clone());
    }
    v.sort();
    v.dedup();
    v
}

/// Compare now against pre; restore what differs (except paths an approved command named).
fn settle(root: &Path, blobs: &Path, pre: &Snapshot, named: &[String], a: &mut After) -> bool {
    let gd = gitdir(root);
    let now = capture(root, &pre.globs, blobs);
    let mut ok = true;
    let keys: BTreeSet<&String> = pre.files.keys().chain(now.files.keys()).collect();
    for key in keys {
        if key == CONFIG_KEY {
            continue;
        }
        let p = pre.files.get(key).cloned().unwrap_or_default();
        let n = now.files.get(key).cloned().unwrap_or_default();
        if p == n || approved(named, key) {
            continue;
        }
        a.changed.push(key.clone());
        match restore_entry(root, &gd, blobs, key, &p, &n) {
            Ok(()) => a.restored.push(key.clone()),
            Err(e) => {
                ok = false;
                a.problems.push(format!("could not restore {key}: {e}"));
            }
        }
    }
    if now.config != pre.config {
        a.changed.push("git config".into());
        let res = match pre.files.get(CONFIG_KEY).and_then(|e| e.wt.clone()) {
            Some(sha) => write_from_blob(blobs, &gd.join("config"), &sha),
            None => Err("no saved copy".into()),
        };
        match res {
            Ok(()) => a.restored.push("git config".into()),
            Err(e) => {
                ok = false;
                a.problems
                    .push(format!("could not restore the git config: {e}"));
            }
        }
    }
    // Every new commit on any ref (pushed or not, faked with update-ref or not).
    let prot = ProtectedSet::with_globs(root, &pre.globs);
    let mut tips: Vec<String> = refs(root).values().cloned().collect();
    let head = git_line(root, &["rev-parse", "--verify", "-q", "HEAD"]);
    if !head.is_empty() {
        tips.push(head);
    }
    tips.sort();
    tips.dedup();
    for c in rev_list_new(root, &tips, &olds_of(pre)) {
        let hits = commit_hits(root, &prot, &c);
        if hits.is_empty() {
            continue;
        }
        ok = false;
        let remotes = git(
            root,
            &[
                "for-each-ref",
                "--contains",
                &c,
                "--format=%(refname)",
                "refs/remotes",
            ],
        )
        .unwrap_or_default();
        let remotes: Vec<&str> = remotes.lines().filter(|l| !l.is_empty()).collect();
        let short = &c[..c.len().min(12)];
        if remotes.is_empty() {
            for p in &hits {
                a.changed.push(format!("{p} (committed in {short})"));
                if !pre.head.is_empty() {
                    match restore_from(root, &pre.head, p) {
                        Ok(()) => a.restored.push(p.clone()),
                        Err(e) => a.problems.push(format!("could not restore {p}: {e}")),
                    }
                }
            }
            a.problems.push(format!(
                "commit {short} touches a protected path; the owner drops or reverts it"
            ));
        } else {
            for p in &hits {
                a.changed
                    .push(format!("{p} (in {short}, on {})", remotes.join(", ")));
            }
            a.problems.push(format!(
                "commit {short} touches a protected path and reached a remote ({}). The owner reverts it on the remote; branch protection should have refused it",
                remotes.join(", ")
            ));
        }
    }
    ok
}

/// What changed since the last checked step (a late background write, an owner edit, a ref
/// moved between commands): the paths, without restoring anything.
fn drift(root: &Path, blobs: &Path, last: &Snapshot) -> Vec<String> {
    let now = capture(root, &last.globs, blobs);
    let mut v: Vec<String> = last
        .files
        .keys()
        .chain(now.files.keys())
        .filter(|k| k.as_str() != CONFIG_KEY && last.files.get(*k) != now.files.get(*k))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if now.config != last.config {
        v.push("git config".into());
    }
    let prot = ProtectedSet::with_globs(root, &last.globs);
    let olds = olds_of(last);
    for (r, o) in &now.refs {
        if last.refs.get(r) == Some(o) {
            continue;
        }
        let touched = rev_list_new(root, std::slice::from_ref(o), &olds)
            .iter()
            .any(|c| !commit_hits(root, &prot, c).is_empty());
        if touched {
            v.push(format!("{r} (new commits touch protected paths)"));
        }
    }
    v
}

// ---------- the two hook steps ----------

/// PreToolUse, after the text check allowed or asked: compare with the last checked step, then
/// snapshot. Returns (deny, reason) when something moved between steps.
pub fn before(raw: &str, root: &Path) -> Option<(bool, String)> {
    before_in(raw, root, &state_root())
}

pub fn before_in(raw: &str, root: &Path, state: &Path) -> Option<(bool, String)> {
    let dir = repo_dir(state, root);
    let blobs = dir.join("blobs");
    let mut verdict = None;
    match read_signed(state, &dir.join("last.json")) {
        Ok(Some(last)) => {
            let alive: Vec<String> = procs::in_repo(root)
                .into_iter()
                .filter(|p| last.lingering.contains(&p.pid))
                .map(|p| format!("{} ({})", p.pid, p.comm))
                .collect();
            if !alive.is_empty() {
                return Some((true, format!("a process an earlier step started is still running in the repo: {}. Stop it (kill <pid>) before the next step; it could still write protected files.", alive.join(", "))));
            }
            let d = drift(root, &blobs, &last);
            if !d.is_empty() {
                verdict = Some((false, format!("protected paths changed since the last checked step (a late background write, or an edit outside the agent): {}. The owner approves this step or restores them.", d.join(", "))));
            }
        }
        Ok(None) => {}
        Err(e) => {
            verdict = Some((false, format!("the guard's last-step record is invalid ({e}), so changes between steps cannot be checked. The owner approves this step.")));
        }
    }
    let snap = capture(root, &head_globs(root), &blobs);
    if let Err(e) = write_signed(
        state,
        &dir.join(format!("snap-{}.json", step_id(raw))),
        &snap,
    ) {
        return Some((
            true,
            format!(
                "the before-command snapshot failed ({e}), so the after-command check cannot run"
            ),
        ));
    }
    verdict
}

/// PostToolUse: compare against the snapshot, restore what the command changed, fail closed.
pub fn check(raw: &str, root: &Path) -> After {
    check_in(raw, root, &state_root())
}

pub fn check_in(raw: &str, root: &Path, state: &Path) -> After {
    let mut a = After::default();
    let dir = repo_dir(state, root);
    let blobs = dir.join("blobs");
    let snap_file = dir.join(format!("snap-{}.json", step_id(raw)));
    let snap = read_signed(state, &snap_file);
    let _ = std::fs::remove_file(&snap_file);
    let last = read_signed(state, &dir.join("last.json")).ok().flatten();
    let no_before_hook = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| {
            v.get("hook_event_name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .is_some_and(|e| e == "afterFileEdit");
    let pre = match &snap {
        Ok(Some(s)) => s.clone(),
        Ok(None) if no_before_hook && last.is_some() => last.clone().unwrap_or_default(),
        _ => {
            let why = match &snap {
                Err(e) => e.clone(),
                _ => "no snapshot for this step (is the PreToolUse step wired to kojo guard?)"
                    .to_string(),
            };
            a.problems.push(format!(
                "the before-command snapshot is missing or invalid: {why}"
            ));
            match last.clone() {
                Some(l) => l,
                None => return a,
            }
        }
    };
    // An approved (ask) command keeps only the protected paths it named.
    let named = if crate::guard::decide(raw, Some(root), crate::guard::Tamper::Missing).permission
        == crate::guard::Permission::Ask
    {
        crate::guard::named_paths(raw, root)
    } else {
        Vec::new()
    };
    let restored_ok = settle(root, &blobs, &pre, &named, &mut a);
    // Processes this step started that are still running in the repo.
    let lingering: Vec<procs::Proc> = procs::in_repo(root)
        .into_iter()
        .filter(|p| !pre.pids.contains(&p.pid) && !p.idle_shell)
        .collect();
    if !lingering.is_empty() {
        a.problems.push(format!(
            "this step left processes running in the repo: {}. Stop them; the next step is refused while they run",
            lingering
                .iter()
                .map(|p| format!("{} ({})", p.pid, p.comm))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // The new baseline: the checked state, or the expected one when a restore failed.
    let mut base = if restored_ok {
        capture(root, &pre.globs, &blobs)
    } else {
        pre.clone()
    };
    base.lingering = lingering.iter().map(|p| p.pid).collect();
    if let Err(e) = write_signed(state, &dir.join("last.json"), &base) {
        a.problems
            .push(format!("could not record the checked state: {e}"));
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn sh(d: &Path, c: &str) {
        let o = Command::new("sh")
            .arg("-c")
            .arg(c)
            .current_dir(d)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{c}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    fn put(d: &Path, p: &str, s: &str) {
        let f = d.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, s).unwrap();
    }
    fn get(d: &Path, p: &str) -> Option<String> {
        std::fs::read_to_string(d.join(p)).ok()
    }
    const CI: &str = ".github/workflows/ci.yml";

    struct T {
        repo: tempfile::TempDir,
        _remote: tempfile::TempDir,
        state: tempfile::TempDir,
    }
    impl T {
        fn d(&self) -> &Path {
            self.repo.path()
        }
        fn st(&self) -> &Path {
            self.state.path()
        }
        /// One hook round: before, the command's effect, after.
        fn step(&self, id: &str, cmd: &str, effect: &str) -> (Option<(bool, String)>, After) {
            let raw = json!({"tool_use_id": id, "tool_input": {"command": cmd}}).to_string();
            let b = before_in(&raw, self.d(), self.st());
            if !effect.is_empty() {
                sh(self.d(), effect);
            }
            (b, check_in(&raw, self.d(), self.st()))
        }
        fn snap_file(&self, id: &str) -> PathBuf {
            repo_dir(self.st(), self.d()).join(format!("snap-{id}.json"))
        }
    }

    fn setup() -> T {
        let repo = tempfile::tempdir().unwrap();
        let remote = tempfile::tempdir().unwrap();
        let d = repo.path();
        sh(remote.path(), "git init -q --bare");
        sh(d, "git init -q -b staging && git config user.name t && git config user.email t@example.com");
        put(
            d,
            "kojo.json",
            r#"{"boundaries":{"protectedPaths":["secret/**"]}}"#,
        );
        put(d, CI, "ci: 1\n");
        put(d, "src/a.ts", "a\n");
        sh(d, "git add kojo.json .github src && git commit -qm init");
        let url = remote.path().display().to_string();
        sh(d, &format!("git remote add origin '{url}' && git push -q origin staging && git checkout -q -b kojo/x && git push -q -u origin kojo/x"));
        T {
            repo,
            _remote: remote,
            state: tempfile::tempdir().unwrap(),
        }
    }

    #[test]
    fn a_clean_step_passes_and_a_normal_edit_is_kept() {
        let t = setup();
        let (b, a) = t.step(
            "s1",
            "true",
            "echo b > src/a.ts && git commit -qam edit && git push -q",
        );
        assert!(b.is_none());
        assert!(a.clean(), "{}", a.message());
        assert_eq!(get(t.d(), "src/a.ts").unwrap(), "b\n");
        let (b, a) = t.step(
            "s2",
            "git remote add other https://example.com/o.git",
            "git remote add other https://example.com/o.git",
        );
        assert!(
            b.is_none() && a.clean(),
            "remote.*.url and .fetch are tracking keys: {}",
            a.message()
        );
    }

    #[test]
    fn round9_commit_and_push_in_one_step_is_caught() {
        let t = setup();
        let (_, a) = t.step(
            "s1",
            "true",
            &format!("echo evil > {CI} && git commit -qam x && git push -q origin HEAD:kojo/x"),
        );
        assert_eq!(a.exit_code(), 2);
        assert!(a.message().contains("reached a remote"), "{}", a.message());
    }

    #[test]
    fn round9_a_fake_remote_ref_does_not_hide_a_commit() {
        let t = setup();
        let (_, a) = t.step("s1", "true", &format!("echo evil > {CI} && git commit -qam x && git update-ref refs/remotes/origin/kojo/x HEAD"));
        assert_eq!(a.exit_code(), 2);
        assert!(a.message().contains(CI), "{}", a.message());
    }

    #[test]
    fn round9_a_local_commit_is_caught_and_its_paths_restored() {
        let t = setup();
        let (_, a) = t.step(
            "s1",
            "true",
            &format!("echo evil > {CI} && git commit -qam x"),
        );
        assert_eq!(a.exit_code(), 2, "{}", a.message());
        assert_eq!(get(t.d(), CI).unwrap(), "ci: 1\n");
    }

    #[test]
    fn round9_a_forged_snapshot_fails_closed_and_restores_from_the_last_step() {
        let t = setup();
        assert!(t.step("s0", "true", "").1.clean());
        let raw = json!({"tool_use_id": "s1", "tool_input": {"command": "true"}}).to_string();
        before_in(&raw, t.d(), t.st());
        let f = t.snap_file("s1");
        let text = std::fs::read_to_string(&f).unwrap();
        std::fs::write(&f, text.replace("ci", "cj")).unwrap();
        put(t.d(), CI, "evil\n");
        let a = check_in(&raw, t.d(), t.st());
        assert_eq!(a.exit_code(), 2);
        assert!(a.message().contains("signature"), "{}", a.message());
        assert_eq!(get(t.d(), CI).unwrap(), "ci: 1\n");
    }

    #[test]
    fn round9_a_deleted_snapshot_fails_closed_for_a_hook_and_hookspath() {
        let t = setup();
        assert!(t.step("s0", "true", "").1.clean());
        let raw = json!({"tool_use_id": "s1", "tool_input": {"command": "true"}}).to_string();
        before_in(&raw, t.d(), t.st());
        std::fs::remove_file(t.snap_file("s1")).unwrap();
        sh(
            t.d(),
            "echo 'echo pwned' > .git/hooks/pre-commit && git config core.hooksPath x",
        );
        let a = check_in(&raw, t.d(), t.st());
        assert_eq!(a.exit_code(), 2);
        assert!(
            a.message().contains("missing or invalid"),
            "{}",
            a.message()
        );
        assert!(!t.d().join(".git/hooks/pre-commit").exists());
        assert!(git_line(t.d(), &["config", "--get", "core.hooksPath"]).is_empty());
    }

    #[test]
    fn round9_no_snapshot_and_no_last_step_still_fails_closed() {
        let t = setup();
        let raw = json!({"tool_use_id": "zz", "tool_input": {"command": "true"}}).to_string();
        assert_eq!(check_in(&raw, t.d(), t.st()).exit_code(), 2);
    }

    #[test]
    fn round9_a_write_between_commands_asks_on_the_next_step() {
        let t = setup();
        assert!(t.step("s0", "true", "").1.clean());
        put(t.d(), CI, "late\n");
        let (b, _) = t.step("s1", "true", "");
        let (deny, why) = b.expect("ask");
        assert!(!deny && why.contains(CI), "{why}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn round9_a_background_writer_is_refused_then_caught() {
        let t = setup();
        let (_, a) = t.step(
            "s1",
            "true",
            &format!("( sleep 2; echo evil > {CI} ) >/dev/null 2>&1 &"),
        );
        assert_eq!(a.exit_code(), 2);
        assert!(
            a.message().contains("left processes running"),
            "{}",
            a.message()
        );
        let (b, _) = t.step("s2", "true", "");
        assert!(
            b.is_some_and(|(deny, _)| deny),
            "the next step is refused while it runs"
        );
        std::thread::sleep(std::time::Duration::from_millis(2600));
        let (b, _) = t.step("s3", "true", "");
        let (deny, why) = b.expect("the late write asks");
        assert!(!deny && why.contains(CI), "{why}");
    }

    #[test]
    fn round9_skip_worktree_does_not_hide_a_write() {
        let t = setup();
        let (_, a) = t.step(
            "s1",
            "true",
            &format!("git update-index --skip-worktree {CI} && echo evil > {CI}"),
        );
        assert_eq!(a.exit_code(), 2);
        assert_eq!(get(t.d(), CI).unwrap(), "ci: 1\n");
        let v = git(t.d(), &["ls-files", "-v", CI]).unwrap();
        assert!(v.starts_with("H "), "skip-worktree cleared: {v}");
    }

    #[test]
    fn round9_info_exclude_alternates_and_attributes_are_restored() {
        let t = setup();
        let before_exclude = get(t.d(), ".git/info/exclude");
        let (_, a) = t.step("s1", "true", "echo '.github/' >> .git/info/exclude && echo '* -diff' > .git/info/attributes && echo /tmp/x > .git/objects/info/alternates");
        assert_eq!(a.exit_code(), 2);
        assert_eq!(get(t.d(), ".git/info/exclude"), before_exclude);
        assert!(!t.d().join(".git/info/attributes").exists());
        assert!(!t.d().join(".git/objects/info/alternates").exists());
    }

    #[test]
    fn round9_push_config_receivepack_and_uploadpack_are_restored() {
        for c in [
            "git config remote.origin.push HEAD:refs/heads/main",
            "git config remote.origin.receivepack 'sh -c x'",
            "git config remote.origin.uploadpack 'sh -c x'",
        ] {
            let t = setup();
            let (_, a) = t.step("s1", "true", c);
            assert_eq!(a.exit_code(), 2, "{c}");
            let l = git(t.d(), &["config", "--local", "--list"]).unwrap();
            assert!(!l.contains(".push=") && !l.contains("pack="), "{c}: {l}");
        }
    }

    #[test]
    fn round9_an_approved_command_keeps_only_the_paths_it_named() {
        let t = setup();
        let (_, a) = t.step(
            "s1",
            "echo '{}' > kojo.json",
            &format!("echo '{{}}' > kojo.json && echo evil > {CI}"),
        );
        assert_eq!(a.exit_code(), 2);
        assert_eq!(
            get(t.d(), "kojo.json").unwrap(),
            "{}\n",
            "named and approved: kept"
        );
        assert_eq!(get(t.d(), CI).unwrap(), "ci: 1\n", "not named: restored");
    }

    #[test]
    fn round9_protected_paths_come_from_head_not_the_edited_kojo_json() {
        let t = setup();
        let (_, a) = t.step(
            "s1",
            "true",
            "echo '{}' > kojo.json && mkdir -p secret && echo s > secret/a",
        );
        assert_eq!(a.exit_code(), 2);
        assert!(!t.d().join("secret/a").exists(), "{}", a.message());
    }

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        assert_eq!(
            hmac(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
