//! Wires the two guard steps into a repo's agent runtimes: the before-command text check
//! (kojo guard) and the after-command check (kojo guard --post). Either alone leaves a gap: the
//! text check cannot see every writer, and the after check needs the before snapshot.
//!
//! Each hook names the kojo binary by absolute path and checks its sha256 before running it, so
//! a different kojo earlier on PATH, or a binary swapped in place, does not run as the guard.
//! Wiring replaces older kojo guard entries and keeps every other entry as it is.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Tools both steps must cover.
pub const TOOLS: [&str; 5] = ["Bash", "Write", "Edit", "MultiEdit", "NotebookEdit"];
/// The matcher wiring writes.
/// Kojo's own MCP tools run through both steps too (they read the repo; the after-check sees
/// anything that moved).
pub const MATCHER: &str = "Bash|Write|Edit|MultiEdit|NotebookEdit|mcp__kojo__.*";

/// The pinned path is per machine, so Claude Code gets it in its per-machine settings file
/// (settings.local.json, which Claude Code keeps out of git). Older guard entries in the shared
/// settings.json are removed.
const CLAUDE: &str = ".claude/settings.local.json";
const CLAUDE_SHARED: &str = ".claude/settings.json";
const CURSOR: &str = ".cursor/hooks.json";
pub(crate) const CHECK_HEAD: &str = "h=$( (sha256sum '";
const CHECK_MID: &str = "' 2>/dev/null || shasum -a 256 '";
const CHECK_CUT: &str = "') | cut -c1-64); [ \"$h\" = \"";
const CHECK_FAIL: &str = "\" ] || { echo 'kojo hook: the kojo binary does not match its pinned sha256, so the guard will not run it. The owner runs kojo init.' >&2; exit 2; }; '";

/// (path, sha256) of a pinned git.
type GitPin = (String, String);

const GIT_HEAD: &str = "export KOJO_GIT='";
const GIT_MID: &str = "' KOJO_GIT_SHA='";
const GIT_TAIL: &str = "'; ";

/// `cmd` with the git pin in front: the hook exports KOJO_GIT (an absolute path) and its sha256
/// before it runs kojo, so every git kojo starts is that file or nothing. The pin is recorded the
/// same way as the kojo pin: by `kojo init`, in the hook and MCP commands.
pub fn with_git(cmd: &str, git: Option<&(PathBuf, String)>) -> String {
    match git {
        Some((p, s)) if !p.to_string_lossy().contains('\'') => {
            format!("{GIT_HEAD}{}{GIT_MID}{s}{GIT_TAIL}{cmd}", p.display())
        }
        _ => cmd.to_string(),
    }
}

/// (git pin, rest) when `cmd` starts with a well-formed git pin; (None, cmd) otherwise.
fn split_git(cmd: &str) -> (Option<(String, String)>, &str) {
    let Some(rest) = cmd.strip_prefix(GIT_HEAD) else {
        return (None, cmd);
    };
    let Some((path, rest)) = rest.split_once(GIT_MID) else {
        return (None, cmd);
    };
    let Some((sha, rest)) = rest.split_once(GIT_TAIL) else {
        return (None, cmd);
    };
    if path.contains('\'')
        || !path.starts_with('/')
        || sha.len() != 64
        || !sha.chars().all(|c| c.is_ascii_hexdigit())
    {
        return (None, cmd);
    }
    (Some((path.to_string(), sha.to_string())), rest)
}

/// The binary this process runs from, canonical, and its sha256.
pub fn exe_pin() -> Result<(PathBuf, String), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the kojo binary: {e}"))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let sha = file_sha(&exe)?;
    Ok((exe, sha))
}

/// The sha256 of a binary, as pinned in the hook commands.
pub fn exe_pin_of(p: &Path) -> Result<String, String> {
    file_sha(p)
}

fn file_sha(p: &Path) -> Result<String, String> {
    std::fs::read(p)
        .map(|b| hex::encode(Sha256::digest(&b)))
        .map_err(|e| format!("cannot read {}: {e}", p.display()))
}

/// The hook command: check the pinned sha256, then run the guard. Any failure exits 2. It
/// carries --wired: the guard then knows the repo's own hook ran it, so a repo that no longer
/// looks managed (its kojo.json and hook entries deleted, its .git moved) is tampering, not an
/// unrelated repo. The form without --wired (before round 25) is still accepted.
pub fn command(exe: &str, sha: &str, post: bool) -> String {
    command_form(exe, sha, post, true, None)
}

/// The hook command with `--root '<repo>'` (round 27, N90): for runtimes that do not tell the
/// hook which project it serves, so a step run from a folder outside any git repo (an added
/// working folder) is still checked as this repo's step.
pub fn command_rooted(exe: &str, sha: &str, post: bool, root: Option<&str>) -> String {
    command_form(exe, sha, post, true, root.filter(|r| ok_root(r)))
}

fn ok_root(r: &str) -> bool {
    r.starts_with('/') && !r.contains('\'') && !r.contains('\n')
}

/// The `--root` this file's commands carry: the repo itself for the Cursor file, none elsewhere.
fn root_for(file: &str, root: &Path) -> Option<String> {
    (file == CURSOR)
        .then(|| std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()))
        .map(|r| r.to_string_lossy().to_string())
        .filter(|r| ok_root(r))
}

fn command_form(exe: &str, sha: &str, post: bool, wired: bool, root: Option<&str>) -> String {
    let base = match (post, wired) {
        (true, true) => "guard --post --wired",
        (false, true) => "guard --wired",
        (true, false) => "guard --post",
        (false, false) => "guard",
    };
    let step = match root {
        Some(r) if wired => format!("{base} --root '{r}'"),
        _ => base.to_string(),
    };
    format!("[ -x '{exe}' ] || {{ echo 'kojo hook: the pinned kojo binary {exe} is missing, so the guard cannot run. The owner reinstalls kojo and runs kojo init.' >&2; exit 2; }}; {CHECK_HEAD}{exe}{CHECK_MID}{exe}{CHECK_CUT}{sha}{CHECK_FAIL}{exe}' {step} || exit 2")
}

/// The MCP server command: the same sha256 check as the hooks, then `kojo mcp`.
pub fn mcp_command(exe: &str, sha: &str) -> String {
    format!("[ -x '{exe}' ] || {{ echo 'kojo mcp: the pinned kojo binary {exe} is missing. The owner reinstalls kojo and runs kojo init.' >&2; exit 2; }}; {CHECK_HEAD}{exe}{CHECK_MID}{exe}{CHECK_CUT}{sha}{CHECK_FAIL}{exe}' mcp")
}

/// (exe, sha) when an MCP entry is exactly the pinned form this module writes.
fn parse_mcp(entry: &Value) -> Option<(String, String)> {
    parse_mcp_git(entry).map(|x| (x.0, x.1))
}

/// (exe, sha, git pin) for an MCP entry in the pinned form.
fn parse_mcp_git(entry: &Value) -> Option<(String, String, Option<GitPin>)> {
    if entry["command"] != "/bin/sh"
        || entry["args"].as_array().map(Vec::len) != Some(2)
        || entry["args"][0] != "-c"
    {
        return None;
    }
    let (git, cmd) = split_git(entry["args"][1].as_str()?);
    let rest = &cmd[cmd.find(CHECK_HEAD)? + CHECK_HEAD.len()..];
    let (exe, _) = rest.split_once(CHECK_MID)?;
    let (_, after) = rest.split_once(CHECK_CUT)?;
    let (sha, _) = after.split_once(CHECK_FAIL)?;
    (!exe.contains('\'') && mcp_command(exe, sha) == cmd)
        .then(|| (exe.to_string(), sha.to_string(), git))
}

/// (post, exe, sha) when cmd is exactly a command this module writes.
fn parse(cmd: &str) -> Option<(bool, String, String)> {
    parse_git(cmd).map(|x| (x.0, x.1, x.2))
}

/// (post, exe, sha, git pin) when cmd is exactly a command this module writes.
fn parse_git(cmd: &str) -> Option<(bool, String, String, Option<GitPin>)> {
    let (git, cmd) = split_git(cmd);
    let rest = &cmd[cmd.find(CHECK_HEAD)? + CHECK_HEAD.len()..];
    let (exe, _) = rest.split_once(CHECK_MID)?;
    let (_, after) = rest.split_once(CHECK_CUT)?;
    let (sha, _) = after.split_once(CHECK_FAIL)?;
    if exe.contains('\'') || sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    // The --root form (round 27): the path between " --root '" and the closing "' || exit 2".
    let root = cmd
        .strip_suffix("' || exit 2")
        .and_then(|c| c.rsplit_once(" --root '"))
        .map(|(_, r)| r)
        .filter(|r| ok_root(r));
    [(false, true), (true, true), (false, false), (true, false)]
        .into_iter()
        .find(|(post, wired)| {
            command_form(exe, sha, *post, *wired, None) == cmd
                || root.is_some_and(|r| command_form(exe, sha, *post, *wired, Some(r)) == cmd)
        })
        .map(|(post, _)| (post, exe.to_string(), sha.to_string(), git))
}

/// Every (path, sha256) git pin the hook and MCP commands in this repo carry.
pub fn pinned_git(root: &Path) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for file in [CLAUDE_SHARED, CLAUDE, CURSOR] {
        let Ok(Some(j)) = read_json(&root.join(file)) else {
            continue;
        };
        for ev in [
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "beforeShellExecution",
            "afterShellExecution",
            "afterFileEdit",
            "preToolUse",
            "postToolUse",
        ] {
            for (c, _) in commands(&j, ev) {
                if let Some((_, _, _, Some(g))) = parse_git(&c) {
                    v.push(g);
                }
            }
        }
    }
    for file in [MCP_CLAUDE, MCP_CURSOR] {
        if let Ok(Some(j)) = read_json(&root.join(file)) {
            if let Some((_, _, Some(g))) = parse_mcp_git(&j["mcpServers"]["kojo"]) {
                v.push(g);
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Doctor's git check: Ok(summary) when the pinned git still matches, Err(why) when it does not,
/// and Ok("not pinned") text via None when no hook carries a pin yet.
pub fn git_pin_check(root: &Path) -> Option<Result<String, String>> {
    let pins = pinned_git(root);
    if pins.is_empty() {
        return None;
    }
    let mut bad = Vec::new();
    for (p, sha) in &pins {
        match std::fs::read(p).map(|b| hex::encode(Sha256::digest(&b))) {
            Ok(s) if s == *sha => {}
            Ok(_) => bad.push(format!(
                "{p} no longer matches its pinned sha256 (swapped or upgraded)"
            )),
            Err(_) => bad.push(format!("{p} is missing or unreadable")),
        }
    }
    Some(if bad.is_empty() {
        Ok(format!("git pinned at {}", pins[0].0))
    } else {
        Err(bad.join("; "))
    })
}

/// Every sha256 a pinned hook or MCP entry in this repo names. This is Kojo's one pin: kojo init
/// writes it, the hook and MCP commands check it before they run the binary, and
/// `kojo guard --verify`, doctor and try compare the running binary with it.
pub fn pinned_shas(root: &Path) -> Vec<String> {
    let mut v = Vec::new();
    for file in [CLAUDE_SHARED, CLAUDE, CURSOR] {
        let Ok(Some(j)) = read_json(&root.join(file)) else {
            continue;
        };
        for ev in [
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "beforeShellExecution",
            "afterShellExecution",
            "afterFileEdit",
            "preToolUse",
            "postToolUse",
        ] {
            for (c, _) in commands(&j, ev) {
                if let Some((_, _, sha)) = parse(&c) {
                    v.push(sha);
                }
            }
        }
    }
    for file in [MCP_CLAUDE, MCP_CURSOR] {
        if let Ok(Some(j)) = read_json(&root.join(file)) {
            if let Some((_, sha)) = parse_mcp(&j["mcpServers"]["kojo"]) {
                v.push(sha);
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Any hook command that looks like a kojo guard step (pinned, bare, or the older script).
fn looks_like_guard(cmd: &str) -> bool {
    parse(cmd).is_some() || (cmd.contains("kojo") && cmd.contains("guard"))
}

fn matcher_covers(m: Option<&str>) -> bool {
    match m.map(str::trim) {
        None | Some("") | Some("*") => true,
        Some(m) => {
            let parts: Vec<&str> = m.split('|').map(str::trim).collect();
            TOOLS.iter().all(|t| parts.contains(t))
        }
    }
}

/// (command, matcher) for every hook under hooks.<event>, in both the Claude shape (matcher
/// groups with a hooks list) and the Cursor shape (a flat list of {command}).
fn commands(v: &Value, event: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for e in v
        .pointer(&format!("/hooks/{event}"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let m = e.get("matcher").and_then(Value::as_str).map(str::to_string);
        if let Some(c) = e.get("command").and_then(Value::as_str) {
            out.push((c.to_string(), m.clone()));
        }
        for h in e
            .get("hooks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(c) = h.get("command").and_then(Value::as_str) {
                out.push((c.to_string(), m.clone()));
            }
        }
    }
    out
}

fn events(file: &str) -> (&'static [&'static str], &'static [&'static str]) {
    if file == CURSOR {
        (
            &["beforeShellExecution"],
            &["afterShellExecution", "afterFileEdit"],
        )
    } else {
        (&["PreToolUse"], &["PostToolUse"])
    }
}

/// After-step events init writes but an older wiring may lack (round 26): checked when present,
/// never required, so a repo wired before them keeps passing.
fn optional_post(file: &str) -> &'static [&'static str] {
    if file == CURSOR {
        &[]
    } else {
        &["PostToolUseFailure"]
    }
}

/// Why the pinned binary cannot be trusted, if it cannot.
fn pin_problem(exe: &str, sha: &str) -> Option<String> {
    let p = Path::new(exe);
    let meta = match std::fs::metadata(p) {
        Ok(m) => m,
        Err(_) => return Some(format!("the hook's kojo binary {exe} is missing")),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Some(me) = current_uid() else {
            return Some(format!(
                "cannot read the current user id, so the owner of the hook's kojo binary {exe} cannot be checked"
            ));
        };
        if meta.uid() != me && meta.uid() != 0 {
            return Some(format!(
                "the hook's kojo binary {exe} is owned by another user"
            ));
        }
        if meta.mode() & 0o022 != 0 {
            return Some(format!(
                "the hook's kojo binary {exe} is writable by group or others"
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    match file_sha(p) {
        Ok(s) if s == sha => None,
        Ok(s) => Some(format!(
            "the hook's kojo binary {exe} has sha256 {}, not the pinned {} (swapped or upgraded)",
            &s[..12],
            &sha[..12]
        )),
        Err(e) => Some(e),
    }
}

/// The current user's uid, read once per process: from /proc when it exists (Linux), else from
/// the owner of a new probe file in the temp dir (no libc call). None when neither works, so the
/// caller can say so instead of comparing against a guessed uid.
#[cfg(unix)]
fn current_uid() -> Option<u32> {
    static UID: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *UID.get_or_init(read_uid)
}

#[cfg(unix)]
fn read_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        if let Some(uid) = s
            .lines()
            .find(|l| l.starts_with("Uid:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|u| u.parse().ok())
        {
            return Some(uid);
        }
    }
    // create_new never reuses an existing file, so a probe planted by another user (or left by a
    // crashed run with the same pid) cannot lend us its owner. The counter keeps names unique.
    static N: AtomicU64 = AtomicU64::new(0);
    for _ in 0..8 {
        let probe = std::env::temp_dir().join(format!(
            "kojo-uid-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let Ok(f) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        else {
            continue;
        };
        let uid = f.metadata().ok().map(|m| m.uid());
        drop(f);
        let _ = std::fs::remove_file(&probe);
        return uid;
    }
    None
}

/// Problems with one runtime file: an edited or unpinned guard command, a matcher that misses a
/// tool, a missing step, or a pin that no longer matches. (wired at all, problems)
/// `pins`: also hash the pinned binary (slow for a large binary). The hook command checks the
/// hash itself on every run, so a per-step wiring check can leave it out.
fn file_problems_pins(file: &str, v: &Value, pins: bool) -> (bool, Vec<String>) {
    let (pre_events, post_events) = events(file);
    let mut problems = Vec::new();
    let mut any = false;
    let mut step = |evs: &[&str], post: bool, problems: &mut Vec<String>| -> bool {
        let mut all = true;
        for ev in evs {
            let mut found = false;
            for (c, m) in commands(v, ev) {
                if !looks_like_guard(&c) {
                    continue;
                }
                any = true;
                match parse(&c) {
                    None => problems.push(format!("{file} {ev} has a kojo guard command that is not the pinned form kojo init writes")),
                    Some((p, _, _)) if p != post => problems.push(format!("{file} {ev} runs the wrong guard step")),
                    Some((_, exe, sha)) => {
                        if file != CURSOR && !matcher_covers(m.as_deref()) {
                            problems.push(format!("{file} {ev} matcher {:?} does not cover all of {}", m.unwrap_or_default(), TOOLS.join(", ")));
                        } else if let Some(p) = pins.then(|| pin_problem(&exe, &sha)).flatten() {
                            problems.push(p);
                        } else {
                            found = true;
                        }
                    }
                }
            }
            all &= found;
        }
        all
    };
    let pre = step(pre_events, false, &mut problems);
    let post = step(post_events, true, &mut problems);
    for ev in optional_post(file) {
        let _ = step(&[ev], true, &mut problems);
    }
    if any && !pre {
        problems.push(format!(
            "{file} does not run kojo guard before each tool call"
        ));
    }
    if any && !post {
        problems.push(format!(
            "{file} does not run kojo guard --post after each tool call"
        ));
    }
    problems.dedup();
    (any, problems)
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(path) {
        Err(_) => Ok(None),
        Ok(t) => serde_json::from_str::<Value>(&t)
            .map(Some)
            .map_err(|e| format!("{} is not valid JSON: {e}", path.display())),
    }
}

/// Drops every kojo guard hook under hooks.<event> (empty groups too), keeping the rest.
fn drop_guard(v: &mut Value, event: &str) {
    let Some(list) = v
        .pointer_mut(&format!("/hooks/{event}"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    list.retain_mut(|e| {
        if e.get("command")
            .and_then(Value::as_str)
            .is_some_and(looks_like_guard)
        {
            return false;
        }
        if let Some(hs) = e.get_mut("hooks").and_then(Value::as_array_mut) {
            hs.retain(|h| {
                !h.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(looks_like_guard)
            });
            return !hs.is_empty();
        }
        true
    });
}

fn push_event(v: &mut Value, event: &str, entry: Value) {
    if !v["hooks"].is_object() {
        v["hooks"] = json!({});
    }
    if !v["hooks"][event].is_array() {
        v["hooks"][event] = json!([]);
    }
    if let Some(a) = v["hooks"][event].as_array_mut() {
        a.push(entry);
    }
}

/// Writes both steps, pinned to this binary, into .claude/settings.local.json and .cursor/hooks.json.
/// Returns the files it changed.
pub fn wire(root: &Path, rt: &Runtimes) -> Result<Vec<String>, String> {
    let (exe, sha) = exe_pin()?;
    wire_for(root, &exe.to_string_lossy(), &sha, rt)
}

pub fn wire_with(root: &Path, exe: &str, sha: &str) -> Result<Vec<String>, String> {
    wire_for(root, exe, sha, &Runtimes::BOTH)
}

/// Which agent runtimes get files. A runtime's file is written when it is wanted, or updated
/// when it already exists (so every pin stays current); no Cursor files for Claude-only users.
#[derive(Clone, Copy, Debug)]
pub struct Runtimes {
    pub claude: bool,
    pub cursor: bool,
}

impl Runtimes {
    pub const BOTH: Runtimes = Runtimes {
        claude: true,
        cursor: true,
    };
    /// From the runtime adapter kind in kojo.json.
    pub fn for_kind(kind: &str) -> Runtimes {
        match kind {
            // cmux runs every writer station on Claude Code (cmux::station_run).
            "claude-code" | "cmux" => Runtimes {
                claude: true,
                cursor: false,
            },
            "cursor" => Runtimes {
                claude: false,
                cursor: true,
            },
            _ => Runtimes::BOTH,
        }
    }
    /// From the repo's kojo.json (both when it is missing or names another runtime).
    pub fn for_repo(root: &Path) -> Runtimes {
        let kind = crate::config::load(root)
            .ok()
            .and_then(|c| {
                c.raw
                    .pointer("/adapters/runtime/kind")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_default();
        Runtimes::for_kind(&kind)
    }
    /// The MCP files to write for these runtimes, plus any that already exist.
    pub fn mcp_files(&self, root: &Path) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.claude || root.join(MCP_CLAUDE).exists() {
            v.push(MCP_CLAUDE);
        }
        if self.cursor || root.join(MCP_CURSOR).exists() {
            v.push(MCP_CURSOR);
        }
        v
    }
}

pub fn wire_for(root: &Path, exe: &str, sha: &str, rt: &Runtimes) -> Result<Vec<String>, String> {
    if exe.contains('\'') {
        return Err(format!("the kojo binary path {exe} has a quote; move it"));
    }
    let git = crate::git::trusted_git_pin();
    let (pre, post) = (
        with_git(&command(exe, sha, false), git.as_ref()),
        with_git(&command(exe, sha, true), git.as_ref()),
    );
    let mut changed = Vec::new();
    for file in [CLAUDE_SHARED, CLAUDE, CURSOR] {
        let path = root.join(file);
        let existing = read_json(&path)?;
        if file == CLAUDE_SHARED && existing.is_none() {
            continue;
        }
        if existing.is_none() && ((file == CLAUDE && !rt.claude) || (file == CURSOR && !rt.cursor))
        {
            continue;
        }
        let mut v = existing.unwrap_or_else(|| json!({}));
        if !v.is_object() {
            return Err(format!(
                "{file} is not a JSON object; wire the hooks by hand"
            ));
        }
        let before = v.clone();
        let (pre_events, post_events) = events(file);
        for ev in pre_events
            .iter()
            .chain(post_events)
            .chain(optional_post(file))
        {
            drop_guard(&mut v, ev);
        }
        if file == CLAUDE_SHARED {
            // Only clean out older guard entries here.
        } else if file == CURSOR {
            if v.get("version").is_none() {
                v["version"] = json!(1);
            }
            // Round 27 (N90): Cursor's commands name the repo with --root.
            let r = root_for(file, root);
            let pre = with_git(&command_rooted(exe, sha, false, r.as_deref()), git.as_ref());
            let post = with_git(&command_rooted(exe, sha, true, r.as_deref()), git.as_ref());
            push_event(
                &mut v,
                "beforeShellExecution",
                json!({"command": pre, "timeout": 10}),
            );
            for e in ["afterShellExecution", "afterFileEdit"] {
                push_event(&mut v, e, json!({"command": post, "timeout": 60}));
            }
        } else {
            push_event(
                &mut v,
                "PreToolUse",
                json!({"matcher": MATCHER, "hooks": [{"type": "command", "command": pre}]}),
            );
            push_event(
                &mut v,
                "PostToolUse",
                json!({"matcher": MATCHER, "hooks": [{"type": "command", "command": post}]}),
            );
            // A failed tool call gets PostToolUseFailure instead of PostToolUse (round 26): the
            // after-check runs for it too, so its before snapshot is never left in flight.
            push_event(
                &mut v,
                "PostToolUseFailure",
                json!({"matcher": MATCHER, "hooks": [{"type": "command", "command": post}]}),
            );
        }
        if v != before {
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)
                    .map_err(|e| format!("cannot create {}: {e}", d.display()))?;
            }
            let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n";
            std::fs::write(&path, text).map_err(|e| format!("cannot write {file}: {e}"))?;
            changed.push(file.to_string());
        }
    }
    // Both files hold this machine's absolute binary path: keep them out of git.
    if ignore(
        root,
        &[CLAUDE, CURSOR],
        "kojo guard hooks (absolute binary path, per machine)",
    )? {
        changed.push(".gitignore".to_string());
    }
    Ok(changed)
}

/// Adds missing lines to .gitignore under a comment. Ok(true) when it wrote.
fn ignore(root: &Path, files: &[&str], comment: &str) -> Result<bool, String> {
    let gi = root.join(".gitignore");
    let cur = std::fs::read_to_string(&gi).unwrap_or_default();
    let missing: Vec<&str> = files
        .iter()
        .copied()
        .filter(|f| !cur.lines().any(|l| l.trim().trim_start_matches('/') == *f))
        .collect();
    if missing.is_empty() {
        return Ok(false);
    }
    let mut text = cur.clone();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("# {comment}\n"));
    for f in missing {
        text.push_str(f);
        text.push('\n');
    }
    std::fs::write(&gi, text).map_err(|e| format!("cannot write .gitignore: {e}"))?;
    Ok(true)
}

/// Claude Code project MCP servers.
pub const MCP_CLAUDE: &str = ".mcp.json";
/// Cursor project MCP servers.
pub const MCP_CURSOR: &str = ".cursor/mcp.json";

/// Wires `kojo mcp` (stdio) into .mcp.json and .cursor/mcp.json by absolute path. Only adds or
/// updates the "kojo" server; other servers stay. Both files go in .gitignore (per machine).
pub fn wire_mcp(root: &Path, exe: &str, files: &[&str]) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    let sha = file_sha(Path::new(exe))?;
    let git = crate::git::trusted_git_pin();
    let want = json!({"command": "/bin/sh", "args": ["-c", with_git(&mcp_command(exe, &sha), git.as_ref())]});
    for file in files.iter().copied() {
        let path = root.join(file);
        let mut v = read_json(&path)?.unwrap_or_else(|| json!({}));
        if !v.is_object() {
            return Err(format!(
                "{file} is not a JSON object; add the kojo server by hand"
            ));
        }
        if v.get("mcpServers").is_none_or(|s| !s.is_object()) {
            v["mcpServers"] = json!({});
        }
        if v["mcpServers"]["kojo"] == want {
            continue;
        }
        v["mcpServers"]["kojo"] = want.clone();
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)
                .map_err(|e| format!("cannot create {}: {e}", d.display()))?;
        }
        let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n";
        std::fs::write(&path, text).map_err(|e| format!("cannot write {file}: {e}"))?;
        changed.push(file.to_string());
    }
    if ignore(
        root,
        files,
        "kojo mcp server (absolute binary path, per machine)",
    )? {
        changed.push(".gitignore".to_string());
    }
    Ok(changed)
}

/// Ok(summary) when a runtime file starts `kojo mcp` from an existing binary.
pub fn mcp_check(root: &Path) -> Result<String, String> {
    let mut good = Vec::new();
    let mut bad: Vec<String> = Vec::new();
    for file in [MCP_CLAUDE, MCP_CURSOR] {
        let Ok(Some(v)) = read_json(&root.join(file)) else {
            continue;
        };
        let s = &v["mcpServers"]["kojo"];
        if s.is_null() {
            continue;
        }
        match parse_mcp(s) {
            None => bad.push(format!(
                "{file} has a kojo MCP entry that is not the pinned form kojo init writes"
            )),
            Some((exe, sha)) => match pin_problem(&exe, &sha) {
                Some(p) => bad.push(format!("{file}: {p}")),
                None => good.push(file),
            },
        }
    }
    if !bad.is_empty() {
        Err(bad.join("; "))
    } else if good.is_empty() {
        Err("kojo mcp is not wired for Claude Code or Cursor".into())
    } else {
        Ok(format!("kojo mcp wired in {}", good.join(", ")))
    }
}

/// Round 14: before init's own write is trusted as the checked state, the files it wrote must
/// still wire the guard exactly as init writes it for this binary: every hook command is
/// byte-equal to the pinned command (same binary path, sha256 and git pin), no hooks are
/// disabled, no permission wildcard for Bash, and the only MCP server is kojo's, byte-equal.
pub fn verify_wiring(
    root: &Path,
    exe: &str,
    sha: &str,
    git: Option<&(PathBuf, String)>,
) -> Result<(), String> {
    check(root)?;
    for file in [CLAUDE, CURSOR] {
        let Some(v) = read_json(&root.join(file))? else {
            continue;
        };
        if let Some(o) = v.as_object() {
            if o.keys().any(|k| k.eq_ignore_ascii_case("disableAllHooks")) {
                return Err(format!("{file} sets disableAllHooks"));
            }
        }
        let allow = v.pointer("/permissions/allow").and_then(Value::as_array);
        if allow
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|a| {
                matches!(
                    a.trim(),
                    "Bash"
                        | "Bash(*)"
                        | "Bash(**)"
                        | "*"
                        | "Write"
                        | "Write(*)"
                        | "Edit"
                        | "Edit(*)"
                )
            })
        {
            return Err(format!(
                "{file} allows every Bash, Write or Edit call without asking"
            ));
        }
        if v.pointer("/permissions/defaultMode")
            .and_then(Value::as_str)
            == Some("bypassPermissions")
            || v.get("enableAllProjectMcpServers") == Some(&Value::Bool(true))
        {
            return Err(format!(
                "{file} turns off permission prompts or approves every project MCP server"
            ));
        }
        let (pre, post) = events(file);
        let hooks = v.get("hooks").and_then(Value::as_object);
        for (ev, _) in hooks.into_iter().flatten() {
            let is_post = post.contains(&ev.as_str()) || optional_post(file).contains(&ev.as_str());
            if !is_post && !pre.contains(&ev.as_str()) {
                return Err(format!(
                    "{file} has a {ev} hook, which kojo init does not write"
                ));
            }
            let rooted = root_for(file, root)
                .map(|r| with_git(&command_rooted(exe, sha, is_post, Some(&r)), git));
            for (c, _) in commands(&v, ev) {
                if c != with_git(&command(exe, sha, is_post), git) && Some(&c) != rooted.as_ref() {
                    return Err(format!(
                        "{file}: a {ev} hook command is not byte-equal to the pinned guard command"
                    ));
                }
            }
        }
    }
    let want = json!({"command": "/bin/sh", "args": ["-c", with_git(&mcp_command(exe, sha), git)]});
    for file in [MCP_CLAUDE, MCP_CURSOR] {
        let Some(v) = read_json(&root.join(file))? else {
            continue;
        };
        let servers = v.get("mcpServers").and_then(Value::as_object);
        for (name, entry) in servers.into_iter().flatten() {
            if name != "kojo" || *entry != want {
                return Err(format!(
                    "{file} has an MCP server ({name}) that is not kojo's pinned entry"
                ));
            }
        }
    }
    Ok(())
}

/// Ok(summary) when at least one runtime file runs both pinned steps for every tool and no file
/// has a broken guard entry; Err(why) otherwise.
pub fn check(root: &Path) -> Result<String, String> {
    check_pins(root, true)
}

/// Whether any of the repo's hook files holds a kojo guard entry at all (well formed or not):
/// such a repo is one kojo manages, whatever the state folder or markers say.
pub fn wired_any(root: &Path) -> bool {
    [CLAUDE_SHARED, CLAUDE, CURSOR].iter().any(|file| {
        read_json(&root.join(file))
            .ok()
            .flatten()
            .is_some_and(|v| file_problems_pins(file, &v, false).0)
    })
}

/// Like check, without hashing the pinned binary (the hook command does that on each run): the
/// guard's per-step check that its hooks are still wired.
pub fn check_wired(root: &Path) -> Result<String, String> {
    check_pins(root, false)
}

fn check_pins(root: &Path, pins: bool) -> Result<String, String> {
    let mut good = Vec::new();
    let mut problems = Vec::new();
    for file in [CLAUDE_SHARED, CLAUDE, CURSOR] {
        let Some(v) = read_json(&root.join(file))? else {
            continue;
        };
        let (any, p) = file_problems_pins(file, &v, pins);
        if any && p.is_empty() {
            good.push(file);
        }
        problems.extend(p);
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    if good.is_empty() {
        return Err(format!("neither {CLAUDE} nor {CURSOR} runs kojo guard before and kojo guard --post after each tool call"));
    }
    // The file the repo's own runtime reads must be wired: a Cursor file does not guard Claude Code.
    let rt = Runtimes::for_repo(root);
    if rt.claude != rt.cursor {
        let (want, kind) = if rt.claude {
            (CLAUDE, "claude-code")
        } else {
            (CURSOR, "cursor")
        };
        if !good.contains(&want) {
            return Err(format!(
                "kojo.json says the runtime is {kind}, but {want} does not run kojo guard before and kojo guard --post after each tool call"
            ));
        }
    }
    Ok(format!(
        "pinned before and after guard steps wired in {}",
        good.join(", ")
    ))
}

/// Why a pinned binary is not hardened: a binary the agent's user owns or can write can be
/// swapped between the hook's sha256 check and its run. Hardened means root-owned, mode 0755.
pub fn hardening_warning(exe: &str) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(exe).ok()?;
        if m.uid() != 0 || m.mode() & 0o7777 != 0o755 {
            return Some(format!(
                "{exe} is owned by uid {} with mode {:o}; a process running as this user can swap it between the hook's sha256 check and its run",
                m.uid(),
                m.mode() & 0o7777
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = exe;
    None
}

/// Hardening warnings for every pinned binary the repo's hooks name.
pub fn binary_warnings(root: &Path) -> Vec<String> {
    let mut exes: Vec<String> = Vec::new();
    for file in [CLAUDE_SHARED, CLAUDE, CURSOR] {
        let Ok(Some(v)) = read_json(&root.join(file)) else {
            continue;
        };
        let (pre, post) = events(file);
        for ev in pre.iter().chain(post).chain(optional_post(file)) {
            for (c, _) in commands(&v, ev) {
                if let Some((_, exe, _)) = parse(&c) {
                    exes.push(exe);
                }
            }
        }
    }
    exes.sort();
    exes.dedup();
    exes.iter().filter_map(|e| hardening_warning(e)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn current_uid_is_the_owner_of_a_file_we_create_from_any_thread() {
        use std::os::unix::fs::MetadataExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("mine");
        std::fs::write(&f, b"").unwrap();
        let owner = std::fs::metadata(&f).unwrap().uid();
        let seen: Vec<Option<u32>> = (0..16)
            .map(|_| std::thread::spawn(current_uid))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert!(
            seen.iter().all(|u| *u == Some(owner)),
            "{seen:?} vs {owner}"
        );
    }

    fn fake_exe(d: &Path) -> (String, String) {
        let p = d.join("bin/kojo");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let sha = file_sha(&p).unwrap();
        (p.display().to_string(), sha)
    }

    #[test]
    fn wire_adds_both_pinned_steps_and_check_passes() {
        let d = tempfile::tempdir().unwrap();
        let (exe, sha) = fake_exe(d.path());
        assert!(check(d.path()).is_err());
        assert_eq!(wire_with(d.path(), &exe, &sha).unwrap().len(), 3);
        let gi = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        assert!(gi.contains(".claude/settings.local.json") && gi.contains(".cursor/hooks.json"));
        assert!(check(d.path()).is_ok(), "{:?}", check(d.path()));
        assert!(
            wire_with(d.path(), &exe, &sha).unwrap().is_empty(),
            "wiring twice changes nothing"
        );
        let c: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join(CURSOR)).unwrap()).unwrap();
        for e in [
            "beforeShellExecution",
            "afterShellExecution",
            "afterFileEdit",
        ] {
            assert_eq!(commands(&c, e).len(), 1, "{e}");
        }
        assert!(parse(&command(&exe, &sha, true)).is_some_and(|p| p.0));
        // Round 27 (N90): the --root form parses back, a quoted or relative root does not.
        let rooted = command_rooted(&exe, &sha, true, Some("/repo/x"));
        assert!(rooted.contains("--root '/repo/x'"));
        assert!(parse(&rooted).is_some_and(|p| p.0));
        assert_eq!(
            command_rooted(&exe, &sha, false, Some("rel")),
            command(&exe, &sha, false)
        );
        assert!(parse(&rooted.replace("/repo/x", "/repo/x' ; evil '")).is_none());
    }

    #[test]
    fn round10_a_swapped_binary_fails_check_and_the_hook_refuses_it() {
        let d = tempfile::tempdir().unwrap();
        let (exe, sha) = fake_exe(d.path());
        wire_with(d.path(), &exe, &sha).unwrap();
        std::fs::write(&exe, b"#!/bin/sh\necho swapped\n").unwrap();
        let e = check(d.path()).unwrap_err();
        assert!(e.contains("not the pinned"), "{e}");
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(command(&exe, &sha, false))
            .output()
            .unwrap();
        assert_eq!(
            o.status.code(),
            Some(2),
            "the hook itself refuses a swapped binary"
        );
        assert!(!String::from_utf8_lossy(&o.stdout).contains("swapped"));
    }

    #[cfg(unix)]
    #[test]
    fn round11_a_user_owned_or_writable_binary_gets_a_hardening_warning() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (exe, sha) = fake_exe(d.path());
        let w =
            hardening_warning(&exe).expect("a temp binary is not root 0755 (or is not root-owned)");
        assert!(w.contains("swap it"), "{w}");
        wire_with(d.path(), &exe, &sha).unwrap();
        assert_eq!(binary_warnings(d.path()).len(), 1);
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert!(hardening_warning(&exe).unwrap().contains("775"));
    }

    #[test]
    fn round11_a_missing_pinned_binary_says_missing() {
        let d = tempfile::tempdir().unwrap();
        let (exe, sha) = fake_exe(d.path());
        wire_with(d.path(), &exe, &sha).unwrap();
        std::fs::remove_file(&exe).unwrap();
        let e = check(d.path()).unwrap_err();
        assert!(e.contains("is missing"), "{e}");
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(command(&exe, &sha, false))
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("is missing"),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    #[test]
    fn round10_bare_or_edited_commands_and_narrow_matchers_fail() {
        let d = tempfile::tempdir().unwrap();
        let (exe, sha) = fake_exe(d.path());
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        let bare = r#"{"hooks":{"PreToolUse":[{"matcher":"Bash|Write|Edit|MultiEdit|NotebookEdit","hooks":[{"type":"command","command":"kojo guard"}]}],"PostToolUse":[{"matcher":"Bash|Write|Edit|MultiEdit|NotebookEdit","hooks":[{"type":"command","command":"echo kojo guard --post"}]}]}}"#;
        std::fs::write(d.path().join(CLAUDE), bare).unwrap();
        let e = check(d.path()).unwrap_err();
        assert!(e.contains("not the pinned form"), "{e}");
        let narrow = json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": command(&exe, &sha, false)}]}],
            "PostToolUse": [{"matcher": "Bash|Write", "hooks": [{"type": "command", "command": command(&exe, &sha, true)}]}]
        }});
        std::fs::write(d.path().join(CLAUDE), narrow.to_string()).unwrap();
        let e = check(d.path()).unwrap_err();
        assert!(e.contains("does not cover"), "{e}");
        // Re-wiring replaces the broken guard entries and keeps the owner's other hooks.
        let mut v = narrow.clone();
        v["hooks"]["PreToolUse"].as_array_mut().unwrap().push(
            json!({"matcher": "Bash", "hooks": [{"type": "command", "command": "echo mine"}]}),
        );
        std::fs::write(d.path().join(CLAUDE), v.to_string()).unwrap();
        wire_with(d.path(), &exe, &sha).unwrap();
        assert!(check(d.path()).is_ok(), "{:?}", check(d.path()));
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join(CLAUDE)).unwrap()).unwrap();
        let pre = commands(&v, "PreToolUse");
        assert_eq!(pre.len(), 2);
        assert!(pre.iter().any(|(c, _)| c == "echo mine"));
    }
}
