//! The guard: a PreToolUse hook that blocks what only the owner may do.
//!
//! Input: hook JSON on stdin (`{"command"}`, `{"tool_input":{"command"}}` or
//! `{"tool_input":{"file_path"}}`). Output: `allow`, `ask` or `deny` JSON.
//! Exit 0 for allow and ask, 2 for deny. Input that does not parse is scanned raw (fail closed).
//! A guardrail for honest mistakes and injected instructions, not a security boundary:
//! branch protection on the VCS host is the real lock.

use crate::adapters;
use crate::glob::GlobSet;
use crate::shell;
use regex::Regex;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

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
    /// This decision, or a stronger one (ask, or deny when deny is true) with reason r.
    pub fn stronger(self, deny: bool, r: &str) -> Self {
        match (deny, self.permission) {
            (true, Permission::Deny) | (false, Permission::Deny) | (false, Permission::Ask) => self,
            (true, _) => Self::deny(r),
            (false, Permission::Allow) => Self::ask(r),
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

/// The protected set for one repo, for checks outside the hook (the after-command check and
/// the protected-paths gate): Kojo-owned paths, CI paths, kojo.json, CODEOWNERS, curl and wget
/// config files and boundaries.protectedPaths.
pub struct ProtectedSet(Paths);

impl ProtectedSet {
    pub fn new(root: &Path) -> Self {
        let mut p = Paths::new(Some(root));
        p.case_from_git = false;
        Self(p)
    }
    /// The same set, with boundaries.protectedPaths taken from a fixed list (the snapshot's, or
    /// HEAD:kojo.json) instead of the working tree's kojo.json, which a command can edit.
    pub fn with_globs(root: &Path, globs: &[String]) -> Self {
        let mut p = Paths::new(None);
        p.root = canonical(root);
        p.repo_root = Some(root.to_path_buf());
        p.repo_prot = Ok(Some(GlobSet::new(globs.iter().map(String::as_str))));
        p.case_from_git = false;
        Self(p)
    }
    /// Repo-relative roots of the Kojo-owned protected paths, to read straight from disk.
    pub fn roots(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .0
            .kojo
            .iter()
            .map(|k| k.trim_end_matches('/').to_string())
            .filter(|k| !k.starts_with(".git/"))
            .collect();
        v.extend(
            [
                ".claude",
                ".cursor",
                "kojo.json",
                "codeowners",
                "docs/codeowners",
                ".curlrc",
                ".wgetrc",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        v.sort();
        v.dedup();
        v
    }
    /// Why a repo-relative path is protected, or None.
    /// No git calls: the configured globs are tried on the real casing and on lowercase.
    pub fn hit(&self, rel: &str) -> Option<String> {
        let orig = rel.replace('\\', "/");
        let lower = orig.to_ascii_lowercase();
        self.0
            .classify(&lower, true)
            .map(|(_, why)| why)
            .or_else(|| match &self.0.repo_prot {
                Ok(Some(set)) if set.is_match(&orig) => {
                    Some(format!("{orig} is in boundaries.protectedPaths"))
                }
                _ => None,
            })
    }
}

/// Integrity of the guard binary against the sha256 pinned in the repo's hooks.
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

/// Compare the binary's SHA-256 with the one pin kojo init writes into the repo's hook and
/// MCP entries (see hooks::pinned_shas). No repo or no pinned entry: Missing.
pub fn tamper_state(exe: &Path, repo_root: Option<&Path>) -> Tamper {
    let pins = repo_root.map(crate::hooks::pinned_shas).unwrap_or_default();
    if pins.is_empty() {
        return Tamper::Missing;
    }
    match std::fs::read(exe) {
        Ok(b) if pins.contains(&crate::gates::sha256_hex(&b)) => Tamper::Ok,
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
            (cmd, file)
        }
        _ => (raw.to_string(), String::new()),
    }
}

/// Keys under tool_input whose strings are file bodies, never run: they are not scanned.
const BODY_KEYS: [&str; 5] = [
    "content",
    "contents",
    "new_string",
    "old_string",
    "new_source",
];

/// Every string leaf of the hook input, split into commands and file paths. A command given as
/// an array is joined; a number becomes text. Keys ending in "path" are paths; file bodies
/// (content, new_string, old_string) are skipped; every other string is checked as a command.
/// Input that is not a JSON object is one raw command.
pub fn input_leaves(raw: &str) -> (Vec<String>, Vec<String>) {
    let v = match serde_json::from_str::<Value>(raw) {
        Ok(v) if v.is_object() => v,
        _ => return (vec![raw.to_string()], Vec::new()),
    };
    let mut cmds = Vec::new();
    let mut files = Vec::new();
    fn walk(v: &Value, key: &str, cmds: &mut Vec<String>, files: &mut Vec<String>) {
        let k = key.to_ascii_lowercase();
        match v {
            Value::String(s) if s.is_empty() => {}
            Value::String(s) if k.ends_with("path") || k == "file" => files.push(s.clone()),
            Value::String(_) if BODY_KEYS.contains(&k.as_str()) => {}
            Value::String(s) => cmds.push(s.clone()),
            Value::Number(n) => cmds.push(n.to_string()),
            Value::Array(a)
                if matches!(k.as_str(), "command" | "cmd" | "args" | "argv")
                    && a.iter().all(|x| x.is_string() || x.is_number()) =>
            {
                let words: Vec<String> = a
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .map(String::from)
                            .unwrap_or_else(|| x.to_string())
                    })
                    .collect();
                cmds.push(words.join(" "));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, key, cmds, files)),
            Value::Object(o) => o.iter().for_each(|(k, x)| walk(x, k, cmds, files)),
            _ => {}
        }
    }
    if let Some(c) = v.get("command") {
        walk(c, "command", &mut cmds, &mut files);
    }
    if let Some(f) = v.get("file_path") {
        walk(f, "file_path", &mut cmds, &mut files);
    }
    if let Some(t) = v.get("tool_input") {
        walk(t, "tool_input", &mut cmds, &mut files);
    }
    (cmds, files)
}

/// A deny with a fixed reason, for refusals decided outside the text rules.
pub fn deny_with(reason: &str) -> Decision {
    Decision::deny(reason)
}

/// The verdict when the hook input cannot be read at all (a read error or invalid UTF-8).
pub fn unreadable_input() -> Decision {
    Decision::deny("the hook input could not be read (not UTF-8 or a read error). Nothing unreadable is allowed.")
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
        "\\.claude/settings(\\.local)?\\.json",
        "\\.git/hooks",
        "\\.git/config",
        "\\.gitmodules",
        "\\.gitattributes",
        "\\.github/CODEOWNERS",
        "\\.github/dependabot\\.yml",
        "\\.githooks",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for p in adapters::all_ci_paths() {
        alts.push(regex::escape(p));
    }
    format!("({})", alts.join("|"))
}

/// Decide one hook call. `repo_root` adds the repo's boundaries.protectedPaths (ask),
/// the current branch and local tags. Deny beats ask beats allow. Every command is checked
/// twice: structurally (shell-aware split, nested commands, argv\[0\] basename, parsed git
/// argv, canonical paths) and by the raw pattern rules, so a gap in one is caught by the other.
/// This is still a guardrail, not a boundary: branch protection on the VCS host is the real lock.
pub fn decide(raw: &str, repo_root: Option<&Path>, tamper: Tamper) -> Decision {
    // A guard that crashes must not allow: any panic here becomes a deny.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decide_inner(raw, repo_root, tamper)
    }))
    .unwrap_or_else(|_| {
        Decision::deny("the guard could not parse this command. Split it into plain steps.")
    })
}

/// For release builds, which abort on panic: print a deny verdict and exit 2 instead of
/// dying with the abort signal (exit 134, which a hook runner reads as allow).
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|_| {
        let d = Decision::deny(
            "the guard hit an internal error on this command. Split it into plain steps.",
        );
        println!("{}", d.to_json());
        std::process::exit(2);
    }));
}

fn decide_inner(raw: &str, repo_root: Option<&Path>, tamper: Tamper) -> Decision {
    if tamper == Tamper::Mismatch {
        return Decision::deny("the guard does not match its pinned sha256 (tamper check). Only the owner changes the guard.");
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Decision::deny(
            "the hook input is empty or was cut off. Nothing unreadable is allowed.",
        );
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<Value>(trimmed).is_err()
    {
        return Decision::deny("the hook input is incomplete JSON. Nothing unreadable is allowed.");
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(Value::Object(_)) | Err(_) => {}
        Ok(_) => {
            return Decision::deny(
                "the hook input is JSON but not an object with a command (null, an array, a number). Nothing unreadable is allowed.",
            )
        }
    }
    let (cmds, files) = input_leaves(raw);
    if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(trimmed) {
        let odd_command = [Some(&Value::Object(o.clone())), o.get("tool_input")]
            .into_iter()
            .flatten()
            .filter_map(|c| c.get("command"))
            .any(|c| {
                !(c.is_string() || c.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
            });
        if odd_command {
            return Decision::deny(
                "the hook input has a command that is not a string (a number, an object). Nothing unreadable is allowed.",
            );
        }
        let is_bash = o
            .get("tool_name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.eq_ignore_ascii_case("bash"));
        let has_any = ["command", "file_path", "tool_input"]
            .iter()
            .any(|k| o.contains_key(*k));
        if !has_any || (is_bash && cmds.iter().all(|c| c.trim().is_empty())) {
            return Decision::deny(
                "the hook input has no command to check ({} or a Bash call without a command). Nothing unreadable is allowed.",
            );
        }
    }
    let paths = Paths::new(repo_root);
    let mut v = Verdicts::default();
    for file in files.iter().filter(|f| !f.trim().is_empty()) {
        let rel = paths.resolve("", file);
        v.add(
            paths
                .classify(&rel, true)
                .map(|(p, why)| (p, format!("{why} ({file})"))),
        );
        if v.deny.is_none() {
            if let Err(e) = &paths.repo_prot {
                v.add(Some((Permission::Ask, format!("{e}, so boundaries.protectedPaths are unknown ({file}). Edit only with the owner's approval."))));
            }
        }
    }
    // A patch, git apply or git am next to any step that writes (in a subshell, a brace group
    // or a later sibling too) asks: that step can swap the patch the guard reads.
    let simple: Vec<shell::SimpleCmd> = cmds
        .iter()
        .filter(|c| !c.trim().is_empty())
        .flat_map(|c| shell::parse(c))
        .collect();
    if simple.iter().any(is_kojo_sandbox)
        && (cmds.iter().any(|c| changes_home(c)) || simple.iter().any(resets_home))
    {
        v.add(Some((Permission::Ask, "HOME is changed next to kojo sandbox, and it moves the folders it uses. Run it without changing HOME.".into())));
    }
    if simple.iter().any(removes_guard_state_parent) {
        v.add(Some((Permission::Deny, "the command deletes, moves or changes a folder that holds the guard's state dir. Only the guard touches it.".into())));
    }
    // The guard's own steps run only from the hooks: a command that runs kojo guard could take a
    // fresh snapshot after its own writes, and one that touches the state dir could forge one.
    if simple.iter().any(runs_kojo_guard) {
        v.add(Some((Permission::Deny, "commands do not run kojo guard (only the hooks do; kojo guard --verify is fine). The owner runs it.".into())));
    }
    if cmds
        .iter()
        .chain(files.iter())
        .any(|t| touches_guard_state(t))
    {
        v.add(Some((Permission::Deny, "the command names the guard's state dir (its snapshots and key) or its marker in the git folder (kojo-guard-seen). Only the guard touches them.".into())));
    }
    // Round 38 (L-c): an inline script that builds a name with kojo- and accepted.
    if simple.iter().any(|c| {
        matches!(
            c.name(),
            "python" | "python3" | "node" | "bun" | "deno" | "perl" | "ruby"
        ) && c
            .argv
            .iter()
            .any(|a| matches!(a.as_str(), "-c" | "-e" | "--eval" | "-p" | "--print"))
            && {
                let t = c.argv.join(" ").to_ascii_lowercase();
                (t.contains("kojo-") && t.contains("accepted"))
                    // Round 40 (L-c2): a path built from decoded text (hex, base64, chr codes)
                    // next to a file call.
                    || (["fromhex", "unhexlify", "b64decode", "base64", "atob(", "chr(", "fromcharcode", "pack(", "bytes(", "\\x", "\\u00", "\\u{", "\\0", "codecs.decode", "fromcodepoint", "decodeuri"]
                        .iter()
                        .any(|k| t.contains(k))
                        && ["open(", "remove", "unlink", "rename", "rmsync", "writefile", "rmdir", "truncate", "os.", "fs.", "shutil", "path"]
                            .iter()
                            .any(|k| t.contains(k)))
            }
    }) {
        v.add(Some((Permission::Ask, "an inline script names kojo- and accepted, or builds a file path from decoded text (hex, base64, chr codes), so the guard cannot read the path; the owner checks it".into())));
    }
    if state_dir_by_glob_or_cd(&simple) {
        v.add(Some((Permission::Deny, "the command reaches the guard's state dir by a glob, or by cd into it or a folder that holds it before a write. Only the guard touches it.".into())));
    }
    for (perm, why) in run_binary_problems(&simple, &paths) {
        v.add(Some((perm, why)));
    }
    for (perm, why) in db_problems(&simple, &paths) {
        v.add(Some((perm, why)));
    }
    for (perm, why) in round12_problems(&simple, &cmds) {
        v.add(Some((perm, why)));
    }
    for (perm, why) in round13_problems(&simple) {
        v.add(Some((perm, why)));
    }
    if simple.iter().any(is_patch_cmd)
        && simple
            .iter()
            .any(|c| !is_patch_cmd(c) && !read_only_step(c))
    {
        v.add(Some((Permission::Ask, "a patch, git apply or git am runs in the same command as a step that writes or moves files (a subshell or group too), so the patch the guard reads may not be the one applied. Run the patch as its own command.".into())));
    }
    for cmd in cmds.iter().filter(|c| !c.trim().is_empty()) {
        if shell::has_brace_expansion(cmd) {
            v.add(Some((Permission::Ask, "the command uses brace expansion ({a,b}), which the guard does not expand. Write the words out.".into())));
        }
        structured(cmd, &paths, &mut v);
        v.add_decision(legacy(cmd));
    }
    v.finish()
}

#[derive(Default)]
struct Verdicts {
    deny: Option<String>,
    ask: Option<String>,
}

impl Verdicts {
    fn add(&mut self, d: Option<(Permission, String)>) {
        match d {
            Some((Permission::Deny, why)) if self.deny.is_none() => self.deny = Some(why),
            Some((Permission::Ask, why)) if self.ask.is_none() => self.ask = Some(why),
            _ => {}
        }
    }
    fn add_decision(&mut self, d: Decision) {
        let why = d
            .reason
            .map(|r| r.trim_start_matches("Kojo rule: ").to_string())
            .unwrap_or_default();
        self.add(Some((d.permission, why)));
    }
    fn finish(self) -> Decision {
        if let Some(d) = self.deny {
            return Decision::deny(&d);
        }
        if let Some(a) = self.ask {
            return Decision::ask(&a);
        }
        Decision::allow()
    }
}

/// Kojo-owned paths: a write is denied. Directories end with '/'.
fn kojo_protected() -> Vec<String> {
    let mut v: Vec<String> = [
        ".claude/settings.json",
        ".claude/settings.local.json",
        ".git/hooks/",
        ".git/config",
        ".gitmodules",
        ".gitattributes",
        ".githooks/",
        ".husky/",
        ".cursor/hooks.json",
        ".github/codeowners",
        ".github/dependabot.yml",
        // Files a runtime or a shell reads to start a command later.
        ".mcp.json",
        ".cursor/mcp.json",
        ".vscode/tasks.json",
        ".envrc",
        ".codex/",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.extend(
        adapters::all_ci_paths()
            .iter()
            .map(|s| s.to_ascii_lowercase()),
    );
    v
}

/// Kojo-owned file names anywhere in the tree: a write is denied.
const KOJO_FILE_NAMES: [&str; 6] = [
    ".npmrc",
    "kojo-guard.sh",
    "kojo-rules.md",
    "hooks.json",
    "skills.lock.json",
    "kojo.sha256",
];

const GIT_WHY: &str = "git config outside the repo can make any later git run a command (uploadpack, fsmonitor, aliases, url rewrites)";
const START_WHY: &str =
    "a shell startup file, user service or login item runs commands later, outside the guard";
const RUNTIME_WHY: &str =
    "a runtime MCP, hook, agent or settings file starts commands for the agent";
const SECRETS_WHY: &str = "ssh and package-manager config run commands or redirect logins (ProxyCommand, ssh keys, .npmrc scripts and registries)";

/// A file or folder outside the repo that changes what later commands run. `rel` is under the
/// home folder, under the config folder (`~/.config` and `$XDG_CONFIG_HOME`) when `config`, or
/// under the data folder (`~/.local/share` and `$XDG_DATA_HOME`) when `data`.
/// `protect`: the text check denies writes to it. `watch`: the post step snapshots it.
pub struct HomeRoot {
    pub rel: &'static str,
    pub config: bool,
    pub data: bool,
    pub dir: bool,
    pub protect: bool,
    pub watch: bool,
    pub why: &'static str,
}

/// The one list both the text check (home_protected_paths) and the post step (post_guard) use.
pub fn home_watch_roots() -> Vec<HomeRoot> {
    let r = |rel, config, dir, protect, watch, why| HomeRoot {
        rel,
        config,
        data: false,
        dir,
        protect,
        watch,
        why,
    };
    let mut v = vec![
        // Global git config is only detected after a step (it is never restored).
        r(".gitconfig", false, false, true, false, GIT_WHY),
        r("git", true, true, true, false, GIT_WHY),
        r("fish", true, true, true, false, START_WHY),
        r("fish/config.fish", true, false, true, true, START_WHY),
        r("fish/conf.d", true, true, true, true, START_WHY),
        r("fish/functions", true, true, true, true, START_WHY),
        r("fish/completions", true, true, true, true, START_WHY),
        r("plasma-workspace/env", true, true, true, true, START_WHY),
        r("systemd/user", true, true, true, true, START_WHY),
        r("systemd/user.control", true, true, true, true, START_WHY),
        r("autostart", true, true, true, true, START_WHY),
        r("environment.d", true, true, true, true, START_WHY),
        r("Code/User/tasks", true, true, true, true, START_WHY),
        r("Library/LaunchAgents", false, true, true, true, START_WHY),
        r(".cursor/mcp.json", false, false, true, true, RUNTIME_WHY),
        r(".cursor/hooks.json", false, false, true, true, RUNTIME_WHY),
        r(".cursor/rules", false, true, true, true, RUNTIME_WHY),
        r(".claude.json", false, false, true, true, RUNTIME_WHY),
        // A project MCP file in the home folder is read by every Claude Code run under it.
        r(".mcp.json", false, false, true, true, RUNTIME_WHY),
        r(
            ".claude/settings.json",
            false,
            false,
            true,
            true,
            RUNTIME_WHY,
        ),
        r(
            ".claude/settings.local.json",
            false,
            false,
            true,
            true,
            RUNTIME_WHY,
        ),
        r(".claude/agents", false, true, true, true, RUNTIME_WHY),
        r(".claude/hooks", false, true, true, true, RUNTIME_WHY),
        r(".claude/plugins", false, true, true, true, RUNTIME_WHY),
        // A folder under skills with .claude-plugin/plugin.json loads as a plugin (hooks, MCP)
        // with no trust dialog; commands and rules run or steer the agent the same way.
        r(".claude/skills", false, true, true, true, RUNTIME_WHY),
        r(".claude/commands", false, true, true, true, RUNTIME_WHY),
        r(".codex/rules", false, true, true, true, RUNTIME_WHY),
        // Codex plugin cache: .mcp.json and hooks of installed plugins (the clone folders and
        // ~/.codex/.tmp are Codex's own and are not read).
        r(".codex/plugins", false, true, true, true, RUNTIME_WHY),
        r(".codex", false, true, true, false, RUNTIME_WHY),
        r(".codex/config.toml", false, false, true, true, RUNTIME_WHY),
        r(".codex/config.json", false, false, true, true, RUNTIME_WHY),
        r(".codex/hooks.json", false, false, true, true, RUNTIME_WHY),
        r(".ssh", false, true, true, true, SECRETS_WHY),
        r(".npmrc", false, false, true, true, SECRETS_WHY),
    ];
    // User units on the systemd path under the data folder (drop-ins run with no symlink).
    v.push(HomeRoot {
        rel: "systemd/user",
        config: false,
        data: true,
        dir: true,
        protect: true,
        watch: true,
        why: START_WHY,
    });
    // Fish loads vendor_conf.d from the data folders too.
    v.push(HomeRoot {
        rel: "fish/vendor_conf.d",
        config: false,
        data: true,
        dir: true,
        protect: true,
        watch: true,
        why: START_WHY,
    });
    for f in [
        ".bashrc",
        ".bash_profile",
        ".bash_login",
        ".bash_logout",
        ".bash_aliases",
        ".profile",
        ".xprofile",
        ".zshrc",
        ".zshenv",
        ".zprofile",
        ".zlogin",
        ".zlogout",
        ".inputrc",
        ".xsessionrc",
    ] {
        v.push(r(f, false, false, true, true, START_WHY));
    }
    v
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Test override: (HOME, XDG_CONFIG_HOME, XDG_DATA_HOME).
#[cfg(test)]
type TestDirs = (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>);

#[cfg(test)]
thread_local! {
    static HOME_OVERRIDE: std::cell::RefCell<TestDirs> = const { std::cell::RefCell::new((None, None, None)) };
}

/// Tests: this thread sees these as HOME, XDG_CONFIG_HOME and XDG_DATA_HOME (the process env is
/// shared). With a HOME given, the XDG folders come only from here, never from the env.
#[cfg(test)]
pub fn set_test_dirs(home: Option<PathBuf>, xdg: Option<PathBuf>, xdg_data: Option<PathBuf>) {
    HOME_OVERRIDE.with(|h| *h.borrow_mut() = (home, xdg, xdg_data));
}

pub fn home_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(h) = HOME_OVERRIDE.with(|h| h.borrow().0.clone()) {
        return Some(h);
    }
    env_dir("HOME")
}

/// `$XDG_CONFIG_HOME` when set (and not just `~/.config` again).
pub fn xdg_config_dir() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

/// `$XDG_DATA_HOME` when set (and not just `~/.local/share` again).
pub fn xdg_data_dir() -> Option<PathBuf> {
    xdg_dir("XDG_DATA_HOME", ".local/share")
}

fn xdg_dir(var: &str, default_rel: &str) -> Option<PathBuf> {
    #[cfg(test)]
    let x = HOME_OVERRIDE.with(|h| {
        let h = h.borrow();
        if h.0.is_some() {
            // A test HOME is set: the folders come from the override only.
            if var == "XDG_CONFIG_HOME" {
                h.1.clone()
            } else {
                h.2.clone()
            }
        } else {
            env_dir(var)
        }
    });
    #[cfg(not(test))]
    let x = env_dir(var);
    let x = x?;
    match home_dir() {
        Some(h) if lexical(&x) == lexical(&h.join(default_rel)) => None,
        _ => Some(x),
    }
}

/// Lowercase canonical paths outside the repo that change what later commands run: git config
/// read by every git (uploadpack, fsmonitor, aliases), shell startup files, user services and
/// login items, and runtime MCP, hook, agent or settings files. (path, why)
fn home_protected_paths() -> Vec<(String, &'static str)> {
    let low = |p: &Path| {
        canonical(p)
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase()
    };
    let mut v: Vec<(String, &'static str)> = vec![("/etc/gitconfig".into(), GIT_WHY)];
    let home = home_dir();
    let xdg = xdg_config_dir();
    let xdg_data = xdg_data_dir();
    for r in home_watch_roots().into_iter().filter(|r| r.protect) {
        if let Some(h) = &home {
            let p = if r.config {
                h.join(".config").join(r.rel)
            } else if r.data {
                h.join(".local/share").join(r.rel)
            } else {
                h.join(r.rel)
            };
            v.push((low(&p), r.why));
        }
        if let (true, Some(x)) = (r.config, &xdg) {
            v.push((low(&x.join(r.rel)), r.why));
        }
        if let (true, Some(x)) = (r.data, &xdg_data) {
            v.push((low(&x.join(r.rel)), r.why));
        }
    }
    v
}

/// A write of git, gh, ssh, kojo or a git-* helper into a folder on PATH (or a usual user bin
/// folder): a later `git` or `gh` would run the planted file. `abs` is lowercase.
fn path_binary_plant(abs: &str) -> Option<(Permission, String)> {
    let (dir, name) = abs.rsplit_once('/')?;
    let planted = matches!(name, "git" | "gh" | "ssh" | "kojo" | "ssh-keygen" | "scp")
        || name.starts_with("git-")
        || name.starts_with("kojo");
    if !planted {
        return None;
    }
    let low = |p: &Path| {
        canonical(p)
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase()
    };
    let dir = if dir.is_empty() {
        "/".to_string()
    } else {
        dir.to_string()
    };
    let mut bins: Vec<String> = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty() && Path::new(d).is_absolute())
        .map(|d| low(Path::new(d)))
        .collect();
    if let Some(h) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        for sub in [
            ".local/bin",
            "bin",
            ".cargo/bin",
            ".bun/bin",
            ".npm-global/bin",
        ] {
            bins.push(low(&PathBuf::from(&h).join(sub)));
        }
    }
    bins.extend(["/usr/local/bin", "/usr/bin", "/bin", "/opt/homebrew/bin"].map(String::from));
    bins.contains(&dir).then(|| {
        (
            Permission::Deny,
            format!("{name} in {dir} sits on PATH, so a later git, gh or ssh would run it instead of the real tool. It is never written from an agent step"),
        )
    })
}

/// A write to a path from home_protected_paths (or, with `exact` false, a folder above one).
fn home_protected(abs: &str, exact: bool) -> Option<(Permission, String)> {
    for (p, why) in home_protected_paths() {
        let inside = abs == p || abs.starts_with(&format!("{p}/"));
        let parent = !exact && p.starts_with(&format!("{}/", abs.trim_end_matches('/')));
        if inside || parent {
            return Some((
                Permission::Deny,
                format!("{why} ({p}); it is protected, so it is never written from an agent step"),
            ));
        }
    }
    None
}

fn comps(p: &str) -> Vec<&str> {
    p.split('/').filter(|c| !c.is_empty()).collect()
}

/// Lexical normalization: collapse //, . and .. (never above the start).
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolve symlinks on the longest existing prefix, keep the rest lexical.
fn canonical(p: &Path) -> PathBuf {
    let mut head = p.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&head) {
            let mut out = c;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return lexical(&out);
        }
        match (head.file_name().map(|f| f.to_os_string()), head.parent()) {
            (Some(f), Some(par)) => {
                tail.push(f);
                head = par.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

struct Paths {
    root: PathBuf,
    repo_root: Option<PathBuf>,
    repo_prot: Result<Option<GlobSet>, String>,
    kojo: Vec<String>,
    /// Ask git for the on-disk casing when a glob misses (one git call per path). Off for the
    /// after-check, which already has real casing from the index and the disk.
    case_from_git: bool,
}

impl Paths {
    fn new(repo_root: Option<&Path>) -> Self {
        let root = repo_root
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let root = canonical(&root);
        let repo_prot = match repo_root {
            None => Ok(None),
            Some(r) => match crate::config::load(r) {
                Ok(cfg) => Ok(Some(GlobSet::new(
                    cfg.strings("boundaries.protectedPaths")
                        .iter()
                        .map(String::as_str),
                ))),
                Err(_)
                    if r.join(crate::CONFIG_NAME).exists()
                        || crate::git::git_ok(r, &["cat-file", "-e", "HEAD:kojo.json"]) =>
                {
                    Err("kojo.json is missing or unreadable".to_string())
                }
                Err(_) => Ok(None),
            },
        };
        Self {
            root,
            repo_root: repo_root.map(Path::to_path_buf),
            repo_prot,
            kojo: kojo_protected(),
            case_from_git: true,
        }
    }

    /// Repo-relative lowercase path ('/' separated) when inside the root, else the absolute
    /// lowercase path. `cwd` is repo-relative.
    fn resolve(&self, cwd: &str, p: &str) -> String {
        let p = p.trim();
        let home = std::env::var("HOME").unwrap_or_default();
        let expanded = if p == "~" {
            PathBuf::from(&home)
        } else if let Some(r) = p.strip_prefix("~/") {
            Path::new(&home).join(r)
        } else {
            PathBuf::from(p)
        };
        let abs = if expanded.is_absolute() {
            expanded
        } else {
            self.root.join(cwd).join(expanded)
        };
        let c = canonical(&lexical(&abs));
        let s = match c.strip_prefix(&self.root) {
            Ok(r) => r.to_string_lossy().to_string(),
            Err(_) => c.to_string_lossy().to_string(),
        };
        s.replace('\\', "/").to_ascii_lowercase()
    }

    /// Kojo-owned (deny), kojo.json or boundaries.protectedPaths (ask), else None.
    /// `exact` false also catches a parent folder of a protected path (rm -rf .github).
    fn classify(&self, rel: &str, exact: bool) -> Option<(Permission, String)> {
        if rel.starts_with('/') {
            if let Some(hit) = home_protected(rel, exact) {
                return Some(hit);
            }
            if let Some(hit) = path_binary_plant(rel) {
                return Some(hit);
            }
        }
        let pc = comps(rel);
        if pc.is_empty() {
            return None;
        }
        if pc.last().is_some_and(|l| {
            matches!(
                l.to_ascii_lowercase().as_str(),
                ".curlrc" | "_curlrc" | "curlrc" | ".wgetrc" | "wgetrc"
            )
        }) {
            return Some((
                Permission::Ask,
                "a curl or wget default config file can change every request. Edit it only with the owner's approval".into(),
            ));
        }
        if let Some(last) = pc.last() {
            if KOJO_FILE_NAMES.contains(last) {
                return Some((Permission::Deny, "protected Kojo file. CI workflows, hooks, agent settings, the guard, KOJO-RULES.md and skills.lock.json change only through an owner-merged PR".into()));
            }
        }
        for k in &self.kojo {
            let kc = comps(k);
            let inside =
                (0..pc.len()).any(|s| pc.len() - s >= kc.len() && pc[s..s + kc.len()] == kc[..]);
            let parent = !exact && pc.len() < kc.len() && kc[..pc.len()] == pc[..];
            if inside || parent {
                return Some((Permission::Deny, format!("protected Kojo path {k}. CI workflows, hooks, agent settings, the guard, KOJO-RULES.md and skills.lock.json change only through an owner-merged PR")));
            }
        }
        if pc
            .last()
            .is_some_and(|l| l.eq_ignore_ascii_case("codeowners"))
        {
            return Some((
                Permission::Ask,
                "CODEOWNERS decides who reviews; edit it only with the owner's approval".into(),
            ));
        }
        if pc.last() == Some(&"kojo.json") {
            return Some((Permission::Ask, "kojo.json is the owner's repo config and ratchet baseline. Edit it only with the owner's approval".into()));
        }
        if let Ok(Some(set)) = &self.repo_prot {
            if !rel.starts_with('/')
                && (set.is_match(rel)
                    || (self.case_from_git && self.match_case_insensitive(set, rel)))
            {
                return Some((Permission::Ask, format!("{rel} is in boundaries.protectedPaths. Edit it only with the owner's approval")));
            }
        }
        None
    }

    fn match_case_insensitive(&self, set: &GlobSet, rel: &str) -> bool {
        // The set holds the configured casing; also try the on-disk casing of an existing file.
        self.repo_root
            .as_ref()
            .and_then(|r| crate::git::git(r, &["ls-files", "--", rel]).ok())
            .map(|out| out.lines().any(|l| set.is_match(l)))
            .unwrap_or(false)
    }
}

struct Facts<'a>(Option<&'a Path>);

impl shell::RepoFacts for Facts<'_> {
    fn push_targets(&self) -> Vec<String> {
        let Some(r) = self.0 else {
            return Vec::new();
        };
        let mut v: Vec<String> =
            crate::git::git(r, &["config", "--get-regexp", r"^remote\..*\.push$"])
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.split_once(' ').map(|(_, v)| v.to_string()))
                .map(|s| {
                    let s = s.trim_start_matches('+');
                    s.split_once(':').map_or(s, |(_, d)| d).to_string()
                })
                .collect();
        let mode = crate::git::git_line(r, &["config", "--get", "push.default"]);
        if matches!(mode.as_str(), "upstream" | "tracking") {
            let b = crate::git::git_line(r, &["symbolic-ref", "-q", "--short", "HEAD"]);
            if !b.is_empty() {
                let m = crate::git::git_line(r, &["config", "--get", &format!("branch.{b}.merge")]);
                if !m.is_empty() {
                    v.push(m);
                }
            }
        }
        v.into_iter()
            .map(|s| s.trim_start_matches("refs/heads/").to_string())
            .collect()
    }
    fn current_branch(&self) -> Option<String> {
        let r = self.0?;
        let b = crate::git::git_line(r, &["rev-parse", "--abbrev-ref", "HEAD"]);
        (!b.is_empty() && b != "HEAD").then_some(b)
    }
    fn is_tag(&self, name: &str) -> bool {
        self.0.is_some_and(|r| {
            crate::git::git_ok(
                r,
                &[
                    "show-ref",
                    "--verify",
                    "--quiet",
                    &format!("refs/tags/{name}"),
                ],
            )
        })
    }
}

/// Commands that write, move or delete the paths they name.
const PATH_WRITERS: [&str; 34] = [
    "tee", "mv", "cp", "rm", "rmdir", "chmod", "chown", "chgrp", "truncate", "ln", "dd", "install",
    "rsync", "unlink", "shred", "touch", "mkdir", "sponge", "patch", "vim", "vi", "nvim", "nano",
    "emacs", "ed", "ex", "code", "subl", "micro", "python", "python3", "node", "ruby", "perl",
];
const FIND_ACTIONS: [&str; 8] = [
    "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprintf", "-fls",
];
const GIT_WRITERS: [&str; 10] = [
    "checkout",
    "restore",
    "rm",
    "mv",
    "apply",
    "am",
    "stash",
    "clean",
    "update-index",
    "switch",
];

/// Paths a download command writes to: curl --output-dir, -o and --output; wget -P, -O and -o
/// (and their long forms); a git host CLI's -D/--dir, -O/--output and the target of a clone.
fn download_targets(c: &shell::SimpleCmd) -> Vec<String> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let (long, short): (&[&str], &[char]) = match name {
        "curl" => (&["--output", "--output-dir"], &['o']),
        "wget" => (
            &[
                "--directory-prefix",
                "--output-document",
                "--output-file",
                "--append-output",
            ],
            &['P', 'O', 'o', 'a'],
        ),
        n if shell::is_vcs_cli(n) => (&["--dir", "--directory", "--output"], &['D', 'O']),
        _ => return Vec::new(),
    };
    let mut out = cwd_download_targets(name, &rest);
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if let Some(f) = w.strip_prefix("--") {
            let (k, v) = match f.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (f, None),
            };
            let key = format!("--{k}");
            if long.contains(&key.as_str()) {
                match v {
                    Some(v) => out.push(v.to_string()),
                    None => {
                        if let Some(n) = rest.get(i + 1) {
                            out.push((*n).to_string());
                        }
                        i += 1;
                    }
                }
            }
        } else if w.len() > 1 && w.starts_with('-') {
            // A short bundle: flag letters, then the first value-taking letter takes the rest of
            // the word, or the next word.
            let chars: Vec<char> = w[1..].chars().collect();
            for (j, ch) in chars.iter().enumerate() {
                if short.contains(ch) {
                    let tail: String = chars[j + 1..].iter().collect();
                    if tail.is_empty() {
                        if let Some(n) = rest.get(i + 1) {
                            out.push((*n).to_string());
                        }
                        i += 1;
                    } else {
                        out.push(tail);
                    }
                    break;
                }
            }
        }
        i += 1;
    }
    out
}

/// Files a download writes without naming them: curl -O/-J/--remote-name(-all) writes the URL
/// basename (inside --output-dir when given); wget without -O writes the basename (inside -P
/// when given), and -r/-m/--mirror fills the directory; gh release or run download without
/// -D writes into the current directory, and --pattern names the files.
fn cwd_download_targets(name: &str, rest: &[&str]) -> Vec<String> {
    let flag_value = |longs: &[&str], short: Option<char>| -> Option<String> {
        let mut i = 0;
        while i < rest.len() {
            let w = rest[i];
            for l in longs {
                if w == *l {
                    return rest.get(i + 1).map(|s| s.to_string());
                }
                if let Some(v) = w.strip_prefix(&format!("{l}=")) {
                    return Some(v.to_string());
                }
            }
            if let Some(s) = short {
                if w.len() > 1 && w.starts_with('-') && !w.starts_with("--") {
                    if let Some(p) = w[1..].find(s) {
                        let tail = &w[1 + p + 1..];
                        return Some(if tail.is_empty() {
                            rest.get(i + 1).map(|s| s.to_string()).unwrap_or_default()
                        } else {
                            tail.to_string()
                        });
                    }
                }
            }
            i += 1;
        }
        None
    };
    let short_flag = |letters: &[char], value_letters: &str| -> bool {
        rest.iter().any(|w| {
            w.len() > 1
                && w.starts_with('-')
                && !w.starts_with("--")
                && w[1..]
                    .chars()
                    .take_while(|c| !value_letters.contains(*c))
                    .chain(w[1..].chars().find(|c| value_letters.contains(*c)))
                    .any(|c| letters.contains(&c))
        })
    };
    // Every non-flag word may be a URL (curl and wget add http:// to a bare host/path).
    let urls = || -> Vec<(String, Vec<String>)> {
        rest.iter()
            .filter(|w| !w.starts_with('-') && !w.is_empty())
            .map(|u| url_parts(u))
            .collect()
    };
    let basenames = || -> Vec<String> {
        urls()
            .into_iter()
            .map(|(_, segs)| match segs.last() {
                Some(b) if !b.is_empty() => b.clone(),
                _ => "index.html".to_string(),
            })
            .collect()
    };
    let join = |dir: &Option<String>, f: String| match dir {
        Some(d) => format!("{}/{f}", d.trim_end_matches('/')),
        None => f,
    };
    match name {
        "curl" => {
            const CURL_VALUE: &str = "dHXouAebcEFKmrTwxyYzCDPQtU";
            let remote = rest.iter().any(|w| {
                matches!(
                    *w,
                    "--remote-name" | "--remote-name-all" | "--remote-header-name"
                )
            }) || short_flag(&['O', 'J'], CURL_VALUE);
            if !remote {
                return Vec::new();
            }
            let dir = flag_value(&["--output-dir"], None);
            basenames().into_iter().map(|b| join(&dir, b)).collect()
        }
        "wget" => {
            const WGET_VALUE: &str = "OoaPeiBtTwlAQRDUYIhH";
            if flag_value(&["--output-document"], Some('O')).is_some() {
                return Vec::new();
            }
            let dir = flag_value(&["--directory-prefix"], Some('P'));
            let recursive = rest
                .iter()
                .any(|w| matches!(*w, "--recursive" | "--mirror"))
                || short_flag(&['r', 'm'], WGET_VALUE);
            let mut out: Vec<String> = basenames().into_iter().map(|b| join(&dir, b)).collect();
            if recursive {
                out.push(dir.clone().unwrap_or_else(|| ".".to_string()));
            }
            // -x (and -r, -m) write host/path, minus the host with -nH and N dirs with --cut-dirs.
            let no_dirs = rest
                .iter()
                .any(|w| matches!(*w, "-nd" | "--no-directories"));
            let force = rest.contains(&"--force-directories")
                || short_flag(&['x'], WGET_VALUE)
                || recursive;
            if force && !no_dirs {
                let no_host = rest
                    .iter()
                    .any(|w| matches!(*w, "-nH" | "--no-host-directories"));
                let cut: usize = flag_value(&["--cut-dirs"], None)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                for (host, segs) in urls() {
                    let mut parts: Vec<String> = Vec::new();
                    if !no_host {
                        parts.push(host);
                    }
                    let n = segs.len();
                    let dirs: Vec<String> = segs
                        .iter()
                        .take(n.saturating_sub(1))
                        .skip(cut)
                        .cloned()
                        .collect();
                    parts.extend(dirs);
                    let file = segs
                        .last()
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| "index.html".to_string());
                    parts.push(file);
                    out.push(join(&dir, parts.join("/")));
                }
            }
            out
        }
        n if shell::is_vcs_cli(n) => {
            let lead: Vec<&str> = rest
                .iter()
                .filter(|w| !w.starts_with('-'))
                .take(2)
                .copied()
                .collect();
            if !matches!(
                lead.as_slice(),
                ["release", "download"] | ["run", "download"]
            ) {
                return Vec::new();
            }
            let dir = flag_value(&["--dir"], Some('D'));
            let mut out = vec![dir.clone().unwrap_or_else(|| ".".to_string())];
            let mut i = 0;
            while i < rest.len() {
                let w = rest[i];
                if w == "-p" || w == "--pattern" || w == "-n" || w == "--name" {
                    if let Some(v) = rest.get(i + 1) {
                        out.push(join(&dir, (*v).to_string()));
                    }
                    i += 1;
                } else if let Some(v) = w
                    .strip_prefix("--pattern=")
                    .or_else(|| w.strip_prefix("--name="))
                {
                    out.push(join(&dir, v.to_string()));
                }
                i += 1;
            }
            out
        }
        _ => Vec::new(),
    }
}

/// git and the git host CLIs: a computed word ($, a substitution, an ANSI-C escape) up to and
/// including the subcommand or verb hides what runs, so it asks.
fn computed_verb(c: &shell::SimpleCmd) -> Option<String> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let upto = if name == "git" {
        git_sub_index(&rest)
    } else if matches!(name, "gh" | "glab" | "hub" | "tea" | "fj") || shell::is_vcs_cli(name) {
        rest.iter()
            .enumerate()
            .filter(|(_, w)| !w.starts_with('-'))
            .nth(1)
            .map_or(rest.len().saturating_sub(1), |(i, _)| i)
    } else {
        return None;
    };
    // A glob (*, ?, [) is computed too: the shell can expand pu[s]h to a file named push.
    let computed = |w: &str| w.contains(['$', '`', '*', '?', '[']);
    c.argv
        .iter()
        .take(upto + 2)
        .find(|w| computed(w))
        .map(|w| format!("{name} with a computed subcommand or verb ({w}), so the guard cannot see what runs. Write it out."))
}

/// Directories a command fills with a whole tree: a host CLI's repo clone (the word after the
/// repo, and every word after --, which goes on to git clone), git clone, git worktree add and
/// git submodule add. Every non-flag word and every --flag=value is a candidate; a URL or a
/// branch name never resolves to a protected path, so checking them costs nothing.
fn tree_targets(c: &shell::SimpleCmd) -> Vec<String> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    // Each word, plus the folder a clone would make from it when no folder is named: its last
    // segment minus .git (o/.husky, https://h/x/.githooks.git).
    let words = |ws: &[&str]| -> Vec<String> {
        let mut out = Vec::new();
        for w in ws {
            let v = if !w.starts_with('-') {
                (*w).to_string()
            } else if w.starts_with("--") {
                match w.split_once('=') {
                    Some((_, v)) => v.to_string(),
                    None => continue,
                }
            } else {
                continue;
            };
            let last = v
                .trim_end_matches('/')
                .rsplit(['/', ':'])
                .next()
                .unwrap_or("")
                .to_string();
            let last = last.strip_suffix(".git").unwrap_or(&last).to_string();
            out.push(v);
            if !last.is_empty() {
                out.push(last);
            }
        }
        out
    };
    if shell::is_vcs_cli(name) {
        let Some(p) = rest.iter().position(|w| *w == "clone") else {
            return Vec::new();
        };
        let after = &rest[p + 1..];
        return match after.iter().position(|w| *w == "--") {
            Some(d) => {
                let mut out: Vec<String> = words(&after[..d]);
                out.extend(words(&after[d + 1..]));
                out
            }
            None => words(after),
        };
    }
    if name != "git" {
        return Vec::new();
    }
    // -C moves where the targets resolve.
    let i = git_sub_index(&rest);
    // Every -C applies in order: git -C .github -C workflows is .github/workflows.
    let mut cdir: Option<String> = None;
    for (p, w) in rest[..i].iter().enumerate() {
        if *w == "-C" {
            if let Some(d) = rest.get(p + 1) {
                cdir = Some(match cdir {
                    Some(prev) if !d.starts_with('/') && !d.starts_with('~') => {
                        format!("{}/{d}", prev.trim_end_matches('/'))
                    }
                    _ => (*d).to_string(),
                });
            }
        }
    }
    let Some(sub) = rest.get(i) else {
        return Vec::new();
    };
    let args = &rest[i + 1..];
    let out = match *sub {
        "clone" => words(args),
        "worktree" if matches!(args.first(), Some(&"add") | Some(&"move")) => words(&args[1..]),
        "submodule" => match args.iter().position(|w| *w == "add") {
            Some(a) => words(&args[a + 1..]),
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    match cdir {
        Some(d) => out
            .into_iter()
            .map(|t| {
                if t.starts_with('/') || t.starts_with('~') {
                    t
                } else {
                    format!("{d}/{t}")
                }
            })
            .collect(),
        None => out,
    }
}

/// Index of git's subcommand in argv[1..]: the first word after the global options.
/// What a `kill` argv's pid words say (round 33, N170).
#[derive(Debug, PartialEq, Eq)]
enum KillPid {
    /// Listed pids above 0, $!, or a variable this command set from $!.
    Plain,
    /// One plain variable the guard cannot read.
    Unread,
    /// 0, -1, a leading - (a group), or arithmetic or command substitution.
    Group,
}

/// `kill` argv that names a pid of 0 or below (round 30, M1), after any signal flag or `--`.
/// Round 33 (N170): a single plain variable is Unread (asked), unless `bang` holds it (set from
/// $! in this command); arithmetic, substitution and a leading - stay Group (denied).
/// Round 34: `lits` holds variables the command set to a literal number (N184, resolved and
/// judged like the number); `arith` says the command has arithmetic expansion, so a
/// substituted pid could be anything (a lone `$(cat app.pid)` otherwise asks, N195).
/// Round 36: the raw text of each kill command in `cmd` (from the word kill to the next ;, &, |
/// or line end) with spaces folded holds an echo or printf of -N or 0.
fn kill_text_echoes_bad(cmd: &str) -> bool {
    let b = cmd.as_bytes();
    let mut out = false;
    let mut i = 0;
    while let Some(k) = cmd[i..].find("kill") {
        let at = i + k;
        i = at + 4;
        // Round 37: /bin/kill, \kill and a quoted "kill" too.
        let word_start = at == 0
            || matches!(
                b[at - 1],
                b' ' | b'\t' | b';' | b'&' | b'|' | b'(' | b'\n' | b'/' | b'\\' | b'"' | b'\''
            );
        let space = |i: usize| matches!(b.get(i), Some(b' ') | Some(b'\t'));
        let word_end =
            space(at + 4) || (matches!(b.get(at + 4), Some(b'"') | Some(b'\'')) && space(at + 5));
        if !word_start || !word_end {
            continue;
        }
        let rest = &cmd[at + 4..];
        let end = rest.find([';', '&', '|', '\n']).unwrap_or(rest.len());
        let mut seg = rest[..end].split_whitespace().collect::<Vec<_>>().join(" ");
        for (a, z) in [
            ("$( ", "$("),
            ("` ", "`"),
            ("\"", ""),
            ("'", ""),
            ("-- ", ""),
        ] {
            seg = seg.replace(a, z);
        }
        out |= [
            "$(echo -",
            "$(echo 0)",
            "$(printf -",
            "$(printf 0)",
            "`echo -",
            "`printf -",
            "`echo 0`",
            "`printf 0`",
        ]
        .iter()
        .any(|e| seg.contains(e));
    }
    out
}

fn kill_pids(
    argv: &[String],
    bang: &std::collections::BTreeSet<String>,
    lits: &std::collections::BTreeMap<String, String>,
    arith: bool,
) -> KillPid {
    let a: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
    // `kill -1` alone names a signal and no pid.
    if a.len() == 1 && a[0].starts_with('-') && a[0] != "--" {
        return KillPid::Plain;
    }
    let mut i = 0;
    match a.first().copied() {
        Some("-l" | "-L" | "--list" | "--table") => return KillPid::Plain,
        Some("-s" | "-n" | "--signal") => i = 2,
        Some("--") => {}
        Some(f) if f.starts_with('-') && f.parse::<i64>().is_err() => i = 1,
        Some(f) if f.starts_with('-') && i == 0 && a.len() > 1 => i = 1, // kill -9 <pids>
        _ => {}
    }
    let mut out = KillPid::Plain;
    for x in a.iter().skip(i).filter(|x| **x != "--") {
        let var = x
            .strip_prefix("${")
            .and_then(|v| v.strip_suffix('}'))
            .or_else(|| x.strip_prefix('$'))
            .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let lit = var.and_then(|v| lits.get(v)).map(String::as_str);
        let x: &str = lit.unwrap_or(x);
        let lone_subst = !arith
            && (x == "$SUBST"
                || (x.starts_with("$(") && x.ends_with(')') && !x.starts_with("$((")));
        if lone_subst {
            out = KillPid::Unread;
            continue;
        }
        if x.contains('`')
            || x.contains("$(")
            || x.contains("SUBST")
            || x.starts_with('-')
            || x.parse::<i64>().is_ok_and(|n| n <= 0)
        {
            return KillPid::Group;
        }
        if lit.is_some() {
            continue;
        }
        if x == "$!" || var.is_some_and(|v| bang.contains(v)) {
            continue;
        }
        if x.contains('$') {
            out = if var.is_some() {
                KillPid::Unread
            } else {
                KillPid::Group
            };
            if out == KillPid::Group {
                return out;
            }
        }
    }
    out
}

/// The code an interpreter runs inline (round 32): python -c, perl, node and ruby -e.
fn interp_code(c: &shell::SimpleCmd) -> Option<String> {
    let name = c.name();
    let flag = match name {
        n if n.starts_with("python") => "-c",
        "perl" | "node" | "ruby" | "nodejs" | "bun" | "deno" => "-e",
        _ => return None,
    };
    let i = c.argv.iter().position(|w| {
        w == flag
            || (name != "node"
                && w.starts_with('-')
                && !w.starts_with("--")
                && w.ends_with(&flag[1..]))
            || (name == "node" && (w == "--eval" || w == "-p" || w == "--print"))
    })?;
    c.argv.get(i + 1).cloned()
}

/// Inline code that signals pid 0 or below: os.kill(-1, ...), os.killpg, process.kill(0),
/// Process.kill(9, -1), perl kill 9, -1 (round 32).
fn code_kills_group(code: &str) -> bool {
    if code.contains("killpg") {
        return true;
    }
    let mut from = 0;
    while let Some(p) = code[from..].find("kill") {
        let s = from + p + 4;
        let tail: String = code[s..].chars().take(40).collect();
        let args = tail.split([';', '\n', '}']).next().unwrap_or_default();
        let words: Vec<&str> = args
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '$' || ch == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        if words
            .iter()
            .any(|w| w.starts_with("-$") || w.parse::<i64>().is_ok_and(|n| n <= 0))
        {
            return true;
        }
        from = s;
    }
    false
}

/// A signal flag by name or number (round 33, N161): -HUP, -USR1, -SIGQUIT, -9.
fn signal_word(w: &str) -> bool {
    let s = w.trim_start_matches('-');
    let s = s.strip_prefix("SIG").unwrap_or(s);
    s.parse::<u32>().is_ok()
        || matches!(
            s,
            "HUP"
                | "INT"
                | "QUIT"
                | "ILL"
                | "TRAP"
                | "ABRT"
                | "BUS"
                | "FPE"
                | "KILL"
                | "USR1"
                | "SEGV"
                | "USR2"
                | "PIPE"
                | "ALRM"
                | "TERM"
                | "CHLD"
                | "CONT"
                | "STOP"
                | "TSTP"
                | "TTIN"
                | "TTOU"
                | "URG"
                | "XCPU"
                | "XFSZ"
                | "VTALRM"
                | "PROF"
                | "WINCH"
                | "IO"
                | "PWR"
                | "SYS"
        )
}

/// Git subcommands known to make no commits (round 32, N142). Anything else, an alias
/// included, counts as making commits.
fn git_sub_makes_no_commits(sub: &str) -> bool {
    matches!(
        sub,
        "status"
            | "log"
            | "diff"
            | "show"
            | "fetch"
            | "add"
            | "rm"
            | "mv"
            | "restore"
            | "checkout"
            | "switch"
            | "branch"
            | "tag"
            | "reset"
            | "rev-parse"
            | "ls-files"
            | "ls-tree"
            | "ls-remote"
            | "cat-file"
            | "blame"
            | "grep"
            | "describe"
            | "shortlog"
            | "rev-list"
            | "for-each-ref"
            | "show-ref"
            | "merge-base"
            | "name-rev"
            | "remote"
            | "config"
            | "clone"
            | "init"
            | "worktree"
            | "help"
            | "version"
            | "reflog"
            | "clean"
            | "gc"
            | "fsck"
            | "check-ignore"
            | "check-attr"
            | "diff-tree"
            | "diff-files"
            | "diff-index"
            | "format-patch"
            | "archive"
            | "count-objects"
            | "var"
            | "apply"
            | "sparse-checkout"
    )
}

/// A pkill or killall pattern that matches the empty string matches every process (round 32,
/// N141): '', '.*', 'a*', '^', '(x)?', 'x|'; one made only of regex signs ('.') matches any name.
fn pattern_matches_all(p: &str) -> bool {
    // Round 33: one that matches every common process name ('[a-z]', '\w') is match-all too.
    const NAMES: [&str; 10] = [
        "kojo", "sh", "bash", "node", "claude", "git", "sleep", "cargo", "python3", "codex",
    ];
    p.is_empty()
        || p.chars().all(|ch| ".*+?^$|()[]{}".contains(ch))
        || regex::Regex::new(p).is_ok_and(|r| r.is_match("") || NAMES.iter().all(|n| r.is_match(n)))
}

/// pgrep with a match-all pattern (round 33): its list feeds a kill the guard cannot see.
fn pgrep_matches_all(argv: &[String]) -> bool {
    let a: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
    a.iter().enumerate().any(|(i, w)| {
        (*w == "-f" && a.get(i + 1).is_some_and(|p| pattern_matches_all(p)))
            || (!w.starts_with('-') && (i == 0 || a[i - 1] != "-f") && pattern_matches_all(w))
    })
}

/// pkill or killall with -u (every process of a user), session or group 0 (this one), or a
/// pattern that matches everything (round 31, round 32 N141).
fn kills_by_user_or_all(argv: &[String]) -> bool {
    let a: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
    let pkill = argv.first().is_some_and(|n| shell::basename(n) == "pkill");
    // Round 32: an empty or match-everything -f pattern.
    if a.iter()
        .enumerate()
        .any(|(i, w)| *w == "-f" && a.get(i + 1).is_some_and(|p| pattern_matches_all(p)))
    {
        return true;
    }
    // Round 32 (N141): -g 0 (and pkill -s 0) is this process group (session).
    let zero_flag =
        |f: &str| f == "-g" || f == "--pgroup" || (pkill && (f == "-s" || f == "--session"));
    if a.iter().enumerate().any(|(i, w)| {
        (zero_flag(w) && a.get(i + 1).is_some_and(|v| v.split(',').any(|x| x == "0")))
            || w.split_once('=')
                .is_some_and(|(f, v)| zero_flag(f) && v.split(',').any(|x| x == "0"))
            || *w == "-g0"
            || (pkill && *w == "-s0")
    }) {
        return true;
    }
    a.iter().any(|w| {
        w.starts_with("--uid")
            || w.starts_with("--euid")
            || w.starts_with("--user")
            || (w.starts_with('-')
                && !w.starts_with("--")
                && !signal_word(w)
                && (w.contains('u') || w.contains('U')))
    }) || a
        .iter()
        .filter(|w| !w.starts_with('-'))
        .any(|w| pattern_matches_all(w))
}

/// A step that runs a script file (round 31, M1): a command named by a path, an interpreter
/// given a file, or a project script runner.
fn runs_script_file(c: &shell::SimpleCmd) -> bool {
    let Some(first) = c.argv.first() else {
        return false;
    };
    if first.contains('/') && !first.starts_with("/usr/") && !first.starts_with("/bin/") {
        return true;
    }
    let name = c.name();
    let file_arg = || {
        c.argv.iter().skip(1).any(|w| !w.starts_with('-'))
            && !c.argv.iter().skip(1).any(|w| w == "-c" || w == "-e")
    };
    match name {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "python" | "python3" | "node"
        | "ruby" | "perl" | "php" | "tsx" | "ts-node" | "source" | "." => file_arg(),
        "deno" | "bun" => c.argv.get(1).is_some_and(|w| w == "run"),
        "npm" | "pnpm" | "yarn" => c.argv.get(1).is_some_and(|w| {
            matches!(w.as_str(), "run" | "run-script" | "exec" | "test" | "start")
        }),
        "make" | "just" | "npx" => true,
        _ => false,
    }
}

pub(crate) fn git_sub_index(rest: &[&str]) -> usize {
    let mut i = 0;
    while i < rest.len() && rest[i].starts_with('-') {
        if matches!(
            rest[i],
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--config-env"
        ) {
            i += 1;
        }
        i += 1;
    }
    i
}

/// The patch files a patch, git apply or git am call reads, or None when it reads a patch the
/// guard cannot see (stdin, a heredoc, a pipe). Some(empty) means it applies nothing.
fn patch_inputs(c: &shell::SimpleCmd) -> Option<Vec<String>> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let stdin_file = c
        .redirects
        .iter()
        .find(|r| r.op == "<" || r.op == "0<")
        .map(|r| r.target.clone());
    let stdin_other = c.redirects.iter().any(|r| r.op.starts_with("<<"));
    let mut files = Vec::new();
    if name == "patch" {
        let mut pos = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let w = rest[i];
            if let Some(v) = w.strip_prefix("--input=") {
                files.push(v.to_string());
            } else if w == "-i" || w == "--input" {
                files.extend(rest.get(i + 1).map(|s| s.to_string()));
                i += 1;
            } else if let Some(v) = w.strip_prefix("-i") {
                files.push(v.to_string());
            } else if matches!(
                w,
                "-p" | "-o" | "-d" | "-D" | "-B" | "-F" | "-r" | "-V" | "-Y" | "-z" | "-g"
            ) {
                i += 1;
            } else if !w.starts_with('-') {
                pos.push(w.to_string());
            }
            i += 1;
        }
        // patch [ORIGFILE [PATCHFILE]]
        files.extend(pos.into_iter().nth(1));
    } else if name == "git" {
        let p = git_sub_index(&rest);
        if !matches!(rest.get(p), Some(&"apply") | Some(&"am")) {
            return Some(Vec::new());
        }
        let args = &rest[p + 1..];
        let control = [
            "--continue",
            "--abort",
            "--skip",
            "--quit",
            "--show-current-patch",
            "--retry",
        ];
        if args.iter().any(|w| control.contains(w)) {
            return Some(Vec::new());
        }
        let read_only = ["--check", "--stat", "--numstat", "--summary"];
        if rest[p] == "apply"
            && args.iter().any(|w| read_only.contains(w))
            && !args.contains(&"--apply")
        {
            return Some(Vec::new());
        }
        files.extend(
            args.iter()
                .filter(|w| !w.starts_with('-'))
                .map(|w| (*w).to_string()),
        );
    } else {
        return Some(Vec::new());
    }
    if files.is_empty() {
        return match stdin_file {
            Some(f) if !stdin_other => Some(vec![f]),
            _ => None,
        };
    }
    Some(files)
}

/// Paths a unified or git diff touches: diff --git a/X b/Y, --- X, +++ X, rename and copy lines.
/// Paths a unified or git diff touches, decoded: C-quoted names ("b/\056github") and a
/// quoted-printable mail body (b/=2Egithub). Err when the patch hides its names: a base64 mail
/// body, or a name that still has a backslash or a non-ASCII byte after decoding.
fn patch_paths(raw: &str) -> Result<Vec<String>, String> {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("content-transfer-encoding: base64") {
        return Err("a base64 mail body".into());
    }
    let qp;
    let text = if lower.contains("content-transfer-encoding: quoted-printable")
        || raw.contains("=2E")
        || raw.contains("=2e")
    {
        qp = qp_decode(raw);
        qp.as_str()
    } else {
        raw
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(r) = line.strip_prefix("diff --git ") {
            out.extend(split_names(r));
        } else if let Some(r) = line
            .strip_prefix("--- ")
            .or_else(|| line.strip_prefix("+++ "))
        {
            let r = r.trim();
            let p = if r.starts_with('"') {
                split_names(r).into_iter().next().unwrap_or_default()
            } else {
                r.split('\t').next().unwrap_or("").trim().to_string()
            };
            if !p.is_empty() && p != "/dev/null" {
                out.push(p);
            }
        } else {
            for k in ["rename from ", "rename to ", "copy from ", "copy to "] {
                if let Some(p) = line.strip_prefix(k) {
                    out.extend(split_names(p.trim()).into_iter().next());
                }
            }
        }
    }
    if let Some(bad) = out.iter().find(|p| p.contains('\\') || !p.is_ascii()) {
        return Err(format!(
            "a file name that still hides characters after decoding ({bad})"
        ));
    }
    Ok(out)
}

/// Names on a diff header: "C quoted" names are unescaped (octal, \t, \n, \", \\), bare
/// names split on spaces.
fn split_names(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b' ' {
            i += 1;
            continue;
        }
        if b[i] == b'"' {
            let mut v: Vec<u8> = Vec::new();
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' && i + 1 < b.len() {
                    let e = b[i + 1];
                    if (b'0'..=b'7').contains(&e) {
                        let mut n: u32 = 0;
                        let mut k = 0;
                        while k < 3 && i + 1 + k < b.len() && (b'0'..=b'7').contains(&b[i + 1 + k])
                        {
                            n = n * 8 + u32::from(b[i + 1 + k] - b'0');
                            k += 1;
                        }
                        v.push((n & 0xff) as u8);
                        i += 1 + k;
                        continue;
                    }
                    let d = match e {
                        b't' => Some(b'\t'),
                        b'n' => Some(b'\n'),
                        b'"' => Some(b'"'),
                        b'\\' => Some(b'\\'),
                        b'a' => Some(7),
                        b'b' => Some(8),
                        b'f' => Some(12),
                        b'v' => Some(11),
                        b'r' => Some(b'\r'),
                        _ => None,
                    };
                    match d {
                        Some(d) => v.push(d),
                        None => {
                            v.push(b'\\');
                            v.push(e);
                        }
                    }
                    i += 2;
                    continue;
                }
                v.push(b[i]);
                i += 1;
            }
            i += 1;
            out.push(String::from_utf8_lossy(&v).into_owned());
        } else {
            let start = i;
            while i < b.len() && b[i] != b' ' {
                i += 1;
            }
            out.push(String::from_utf8_lossy(&b[start..i]).into_owned());
        }
    }
    out
}

/// Quoted-printable: =XX bytes and soft line breaks (= at the end of a line).
fn qp_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut v: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if b.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if b.get(i + 1) == Some(&b'\r') && b.get(i + 2) == Some(&b'\n') {
                i += 3;
                continue;
            }
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|c| hex(*c)),
                b.get(i + 2).and_then(|c| hex(*c)),
            ) {
                v.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        v.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&v).into_owned()
}

/// (host, path segments) of a URL word; a word with no scheme is read as http://word.
fn url_parts(u: &str) -> (String, Vec<String>) {
    let u = u.split(['?', '#']).next().unwrap_or("");
    let rest = u.split_once("://").map_or(u, |(_, r)| r);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let segs: Vec<String> = path.split('/').map(str::to_string).collect();
    let segs = if segs.len() == 1 && segs[0].is_empty() {
        Vec::new()
    } else {
        segs
    };
    (host.to_string(), segs)
}

/// wget -r, -m, --recursive or --mirror (bundled short flags too).
fn wget_recursive(c: &shell::SimpleCmd) -> bool {
    c.argv.iter().skip(1).any(|w| {
        matches!(w.as_str(), "--recursive" | "--mirror")
            || (w.starts_with('-')
                && !w.starts_with("--")
                && w[1..]
                    .chars()
                    .take_while(|ch| !"OoaPeiBtTwlAQRDUYI".contains(*ch))
                    .any(|ch| ch == 'r' || ch == 'm'))
    })
}

/// kojo guard (any flags except a lone --verify), by any path to the binary.
fn runs_kojo_guard(c: &shell::SimpleCmd) -> bool {
    if !shell::is_kojo(c.name()) {
        return false;
    }
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let sub = rest.iter().find(|w| !w.starts_with('-'));
    sub == Some(&"guard") && rest != ["guard", "--verify"]
}

/// The names in a command's words, also inside a quoted script.
fn names(c: &shell::SimpleCmd) -> Vec<String> {
    let text = c.argv.join(" ").replace(['\'', '"', '\\'], "");
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    text.split(|c| !part(c)).map(str::to_string).collect()
}

fn is_kojo_sandbox(c: &shell::SimpleCmd) -> bool {
    let names = names(c);
    let mut rest = names.iter().skip_while(|w| !shell::is_kojo(w));
    rest.any(|w| w == "sandbox")
}

/// Runs a command without HOME, or as a user with another one.
fn resets_home(c: &shell::SimpleCmd) -> bool {
    const USERS: [&str; 6] = ["sudo", "doas", "su", "runuser", "pkexec", "setpriv"];
    c.new_env || USERS.contains(&shell::tool(c.name()).as_str())
}

/// The text names HOME other than to read it as $HOME or ${HOME}: an assignment, or a word that
/// for, read, printf -v, unset, env -u and the like take as a variable. Read as text, since a
/// script passed to sh -c or eval inherits the change.
fn changes_home(cmd: &str) -> bool {
    let text = cmd.replace("\\\n", "").replace(['\'', '"', '\\'], "");
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices("HOME").any(|(at, word)| {
        let (before, after) = (&text[..at], &text[at + word.len()..]);
        // The letters of -uHOME and -vHOME are a flag.
        let name = before.trim_end_matches(ident);
        let whole = name.len() == before.len() || name.ends_with('-');
        let set = after.starts_with('=') || after.starts_with(":=");
        let read = before.ends_with('$') || (before.ends_with("${") && !set);
        whole && !after.starts_with(ident) && !read
    })
}

/// A command line for parallel or sem that names kojo, in a word of its own or in a quoted one.
fn parallel_names_kojo(c: &shell::SimpleCmd) -> bool {
    let tool = shell::tool(c.name());
    let runs = matches!(tool.as_str(), "parallel" | "sem") || tool.starts_with("env_parallel");
    runs && names(c).iter().any(|w| shell::is_kojo(w))
}

/// kojo sandbox creates, fills and deletes the folder that --root and --run name, and exec and
/// start run the words after --. The words before -- must show which folder and which command.
fn kojo_sandbox_problems(c: &shell::SimpleCmd, paths: &Paths) -> Vec<(Permission, String)> {
    let mut out = Vec::new();
    let is_kojo = shell::is_kojo(c.name());
    // Fed words can also be the kojo in front of a guard or sandbox that the text shows.
    let kojo_word =
        |w: &String| w == "guard" || w == "sandbox" || shell::is_kojo(shell::basename(w));
    let fed = c.fed && c.argv.iter().any(kojo_word);
    if fed || c.name().contains("{}") || parallel_names_kojo(c) {
        out.push((Permission::Ask, "xargs, parallel or find adds words when this runs, so the guard cannot see the command, which can be kojo. Write each command out.".into()));
    }
    if !is_kojo {
        return out;
    }
    let end = c.argv.iter().position(|w| w == "--");
    let words = &c.argv[1..end.unwrap_or(c.argv.len())];
    let sub = words.iter().position(|w| !w.starts_with('-'));
    let head = &words[..sub.map_or(words.len(), |i| i + 1)];
    let sandbox = sub.is_some_and(|i| words[i] == "sandbox");
    let seen = if sandbox { words } else { head };
    let computed = seen.iter().find(|w| shell::is_computed(w));
    if let Some(w) = computed {
        out.push((Permission::Ask, format!("kojo with a computed word ({w}), so the guard cannot see what runs or which folder it deletes. Write it out.")));
    }
    if !sandbox && computed.is_none() {
        return out;
    }
    let runs = words.iter().any(|w| w == "exec" || w == "start");
    let help = words.iter().any(|w| w == "--help" || w == "-h");
    if runs && end.is_none() && !help {
        out.push((Permission::Ask, "kojo sandbox exec or start without a plain --, so the guard cannot see the command it runs. Write -- before it.".into()));
    }
    let values = |flag: &str| -> Vec<String> {
        let joined = format!("{flag}=");
        let next = |i: usize| words.get(i + 1).cloned();
        let value = |(i, w): (usize, &String)| match w.strip_prefix(&joined) {
            Some(v) => Some(v.to_string()),
            None => (w == flag).then(|| next(i)).flatten(),
        };
        words.iter().enumerate().filter_map(value).collect()
    };
    for root in values("--root") {
        let dir = PathBuf::from(expand_home(&root));
        if !dir.is_absolute() {
            out.push((Permission::Ask, format!("kojo sandbox --root {root} is not an absolute path, so the guard cannot tell which folder it uses. Give the full path.")));
        }
        if crate::post_guard::overlaps_state(&dir) {
            out.push((Permission::Deny, format!("kojo sandbox --root {root} is, holds or sits in the guard's state dir. Only the guard touches it.")));
        }
        let runs = values("--run").into_iter().map(|run| dir.join(run));
        for d in std::iter::once(dir.clone()).chain(runs) {
            let rel = paths.resolve("", &d.to_string_lossy());
            let hit = paths.classify(&rel, true);
            out.extend(hit.map(|(p, why)| {
                (
                    p,
                    format!(
                        "kojo sandbox uses a protected path: {why} ({})",
                        d.display()
                    ),
                )
            }));
        }
    }
    out
}

/// rm, mv, chmod and friends aimed at a folder that holds the state dir (rm -rf ~/.local/state).
fn removes_guard_state_parent(c: &shell::SimpleCmd) -> bool {
    const WRITERS: [&str; 13] = [
        "rm", "rmdir", "mv", "cp", "chmod", "chown", "find", "rsync", "truncate", "shred", "ln",
        "unlink", "tar",
    ];
    if !WRITERS.contains(&c.name()) {
        return false;
    }
    let state = crate::post_guard::state_root();
    let home = std::env::var("HOME").unwrap_or_default();
    c.argv
        .iter()
        .skip(1)
        .filter(|w| !w.starts_with('-'))
        .any(|w| {
            let w = w.trim_end_matches('/');
            let p = match w.strip_prefix('~') {
                Some(rest) if !home.is_empty() => format!("{home}{rest}"),
                _ => w.to_string(),
            };
            p.len() > 1 && Path::new(&p).is_absolute() && state.starts_with(&p)
        })
}

fn expand_home(w: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return w.to_string();
    }
    let w = w.replace("${HOME}", &home).replace("$HOME", &home);
    match w.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        _ => w,
    }
}

/// A word with a glob that matches the state dir, a folder above it (3 or more levels deep) or
/// a file in it; or a cd into the state dir or a folder above it next to a writing command.
/// Best effort: a path built at run time is not seen (see the after-check limits).
fn state_dir_by_glob_or_cd(simple: &[shell::SimpleCmd]) -> bool {
    let state = crate::post_guard::state_root();
    let mut cands: Vec<String> = state
        .ancestors()
        .filter(|a| a.components().count() >= 4)
        .map(|a| a.to_string_lossy().to_string())
        .collect();
    cands.push(state.join("key").to_string_lossy().to_string());
    cands.push(state.join("0123456789abcdef").to_string_lossy().to_string());
    let globbed = simple.iter().any(|c| {
        c.argv.iter().any(|w| {
            w.contains(['*', '?', '[']) && {
                let set = crate::glob::GlobSet::new([expand_home(w).as_str()]);
                cands.iter().any(|p| set.is_match(p))
            }
        })
    });
    if globbed {
        return true;
    }
    const WRITERS: [&str; 12] = [
        "rm", "rmdir", "mv", "cp", "chmod", "chown", "find", "truncate", "shred", "ln", "unlink",
        "tee",
    ];
    let cd_in = simple.iter().any(|c| {
        matches!(c.name(), "cd" | "pushd")
            && c.argv.get(1).is_some_and(|t| {
                let t = expand_home(t);
                let p = Path::new(t.trim_end_matches('/'));
                p.is_absolute()
                    && p.components().count() >= 4
                    && (state.starts_with(p) || p.starts_with(&state))
            })
    });
    cd_in && simple.iter().any(|c| WRITERS.contains(&c.name()))
}

const GUARDED_TOOLS: [&str; 10] = [
    "gh",
    "git",
    "supabase",
    "psql",
    "kubectl",
    "terraform",
    "aws",
    "gcloud",
    "curl",
    "wget",
];
const SYSTEM_BIN: [&str; 6] = [
    "/usr/bin/",
    "/bin/",
    "/usr/local/bin/",
    "/opt/homebrew/bin/",
    "/usr/sbin/",
    "/sbin/",
];

fn is_binary_file(p: &Path) -> bool {
    use std::io::Read;
    let mut b = [0u8; 4];
    std::fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut b))
        .is_ok()
        && (b == [0x7f, b'E', b'L', b'F']
            || matches!(
                b,
                [0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe] | [0xfe, 0xed, 0xfa, 0xcf]
            ))
}

/// A guarded tool on PATH with the same size and sha256 as p.
fn copy_of_guarded_tool(p: &Path) -> Option<&'static str> {
    let len = std::fs::metadata(p).ok()?.len();
    let mut mine: Option<String> = None;
    let path = std::env::var("PATH").unwrap_or_default();
    for tool in GUARDED_TOOLS {
        for dir in path.split(':').filter(|d| !d.is_empty()) {
            let cand = Path::new(dir).join(tool);
            let Ok(m) = std::fs::metadata(&cand) else {
                continue;
            };
            if m.len() != len || cand == p {
                continue;
            }
            let h = |f: &Path| std::fs::read(f).ok().map(|b| crate::gates::sha256_hex(&b));
            let a = mine.get_or_insert_with(|| h(p).unwrap_or_default()).clone();
            if !a.is_empty() && h(&cand).as_deref() == Some(a.as_str()) {
                return Some(tool);
            }
        }
    }
    None
}

/// A copied or linked binary run by path: ask. The tool rules read argv[0], so a renamed copy
/// of gh or psql would skip them.
fn run_binary_problems(simple: &[shell::SimpleCmd], paths: &Paths) -> Vec<(Permission, String)> {
    let mut out = Vec::new();
    // cp/mv/ln/install to X, then X run in the same input.
    let mut dests: Vec<String> = Vec::new();
    for c in simple {
        if matches!(c.name(), "cp" | "mv" | "ln" | "install" | "rsync") {
            let args: Vec<&String> = c.argv.iter().skip(1).collect();
            let mut i = 0;
            let mut positional: Vec<&String> = Vec::new();
            while i < args.len() {
                let w = args[i].as_str();
                if w == "-t" || w == "--target-directory" {
                    if let Some(d) = args.get(i + 1) {
                        dests.push((*d).clone());
                    }
                    i += 2;
                    continue;
                }
                if let Some(d) = w.strip_prefix("--target-directory=") {
                    dests.push(d.to_string());
                } else if !w.starts_with('-') {
                    positional.push(args[i]);
                }
                i += 1;
            }
            if positional.len() >= 2 {
                dests.push(positional[positional.len() - 1].clone());
            }
        }
    }
    let norm = |s: &str| s.trim_start_matches("./").trim_end_matches('/').to_string();
    for c in simple {
        let Some(a0) = c.argv.first() else {
            continue;
        };
        let n0 = norm(a0);
        if a0.contains('/')
            && dests.iter().any(|d| {
                let d = norm(d);
                !d.is_empty() && (n0 == d || n0.starts_with(&format!("{d}/")))
            })
        {
            out.push((Permission::Ask, format!("{a0} was copied, moved or linked earlier in this command and is run by path, so the tool rules cannot tell what it is. Run the real tool by name.")));
            continue;
        }
        if !a0.contains('/') || SYSTEM_BIN.iter().any(|s| a0.starts_with(s)) {
            continue;
        }
        let p = if Path::new(a0).is_absolute() {
            PathBuf::from(a0)
        } else {
            paths.root.join(a0)
        };
        let in_node_bin = a0.contains("node_modules/.bin/");
        if !on_path_dir(&p) && !in_node_bin && !tracked_in_repo(&p, paths) {
            out.push((Permission::Ask, format!("{a0} is a file that is not on PATH and not tracked in this repo (a copied or downloaded binary), so the tool rules cannot tell what it is. Run the real tool by name, or ask the owner.")));
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() && !in_node_bin {
            out.push((Permission::Ask, format!("{a0} is a symlink, and the tool rules read the name it is run by, not what it points to. Run the real tool by name.")));
        } else if meta.is_file() && is_binary_file(&p) {
            if let Some(tool) = copy_of_guarded_tool(&p) {
                out.push((Permission::Ask, format!("{a0} is a copy of {tool}, run under another name, so the {tool} rules would not see it. Run {tool} by name.")));
            }
        }
    }
    out
}

/// Steps that only read or print their words: gh-shaped words there are data, not a command.
fn prints_words(name: &str) -> bool {
    matches!(
        name,
        "echo"
            | "printf"
            | "grep"
            | "egrep"
            | "fgrep"
            | "rg"
            | "cat"
            | "less"
            | "head"
            | "tail"
            | "wc"
            | "sed"
            | "awk"
            | "git"
            | "test"
            | "["
            | "true"
            | ":"
            | "man"
            | "which"
            | "type"
            | "command"
            | "kojo"
    )
}

/// gh-shaped words (pr merge, release create, api .../merge), whatever the binary is called:
/// a renamed or copied gh runs the same subcommands.
fn gh_shaped(c: &shell::SimpleCmd) -> Option<&'static str> {
    // The real CLIs have their own rules (and messages).
    if prints_words(c.name()) || matches!(c.name(), "gh" | "glab" | "tea" | "hub") {
        return None;
    }
    let words: Vec<&str> = c
        .argv
        .iter()
        .skip(1)
        .map(String::as_str)
        .filter(|w| !w.starts_with('-'))
        .collect();
    let first = *words.first()?;
    // The subcommand comes next, or after one owner/repo value (pr --repo o/r merge).
    let sub = |w: &str| {
        words.get(1) == Some(&w)
            || (words.get(1).is_some_and(|v| v.contains('/')) && words.get(2) == Some(&w))
    };
    match first {
        "pr" | "mr" if sub("merge") => Some("a PR merge"),
        "release" if sub("create") => Some("a release"),
        "api"
            if words.iter().skip(1).any(|w| {
                let w = w.trim_end_matches('/');
                w.ends_with("/merge") || w.contains("/merge?") || w.ends_with("/merges")
            }) =>
        {
            Some("a merge through the API")
        }
        _ => None,
    }
}

/// Round 12 checks: gh-shaped words under any name, user services and login items, kojo init
/// (it rewrites per-machine hook and MCP files) and SQL built by a command substitution.
fn round12_problems(simple: &[shell::SimpleCmd], cmds: &[String]) -> Vec<(Permission, String)> {
    let mut out = Vec::new();
    for c in simple {
        let name = c.name();
        let rest: Vec<&str> = c
            .argv
            .iter()
            .skip(1)
            .map(String::as_str)
            .filter(|w| !w.starts_with('-'))
            .collect();
        if let Some(what) = gh_shaped(c) {
            out.push((Permission::Deny, format!("{} runs {what} (gh-shaped words under another name). Only the owner merges and releases.", c.argv[0])));
        }
        if name == "systemctl"
            && c.argv.iter().any(|w| w == "--user")
            && matches!(
                rest.first(),
                Some(&"enable")
                    | Some(&"start")
                    | Some(&"restart")
                    | Some(&"link")
                    | Some(&"reenable")
            )
        {
            out.push((
                Permission::Ask,
                "systemctl --user enable or start runs a service outside the guard. Ask the owner."
                    .into(),
            ));
        }
        if name == "launchctl"
            && matches!(
                rest.first(),
                Some(&"load")
                    | Some(&"bootstrap")
                    | Some(&"enable")
                    | Some(&"kickstart")
                    | Some(&"submit")
            )
        {
            out.push((
                Permission::Ask,
                "launchctl load runs a login item outside the guard. Ask the owner.".into(),
            ));
        }
        if name == "git" {
            let sub = rest.first().copied();
            let scoped = c
                .argv
                .iter()
                .any(|w| matches!(w.as_str(), "--global" | "--system"));
            let reads = c.argv.iter().any(|w| {
                matches!(
                    w.as_str(),
                    "--get" | "--get-all" | "--get-regexp" | "--list" | "-l" | "--get-urlmatch"
                )
            });
            if sub == Some("config") && scoped && !reads {
                out.push((Permission::Deny, "git config --global or --system changes config every later git reads (it can make git run a command). It is protected, so it is never written from an agent step.".into()));
            }
        }
        if runs_kojo_init(c) {
            out.push((Permission::Ask, "kojo init rewrites kojo.json and the per-machine hook and MCP files. The owner approves it.".into()));
        }
    }
    const CLIENTS: [&str; 8] = [
        "psql",
        "pgcli",
        "usql",
        "mysql",
        "mariadb",
        "sqlite3",
        "sqlcmd",
        "cockroach",
    ];
    if simple.iter().any(|c| CLIENTS.contains(&c.name()))
        && cmds
            .iter()
            .any(|t| t.contains("$(") || t.contains('`') || t.contains("<("))
    {
        out.push((Permission::Ask, "a SQL client runs SQL built by a command substitution ($(...)), so the guard cannot read the statement. Ask the owner.".into()));
    }
    out
}

/// Config keys that make git run a program or read another config file. Matched on the
/// lowercase key; git also reads these from -c, --config-env, GIT_CONFIG_* and config files.
fn git_key_runs_code(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let last = k.rsplit('.').next().unwrap_or("");
    k.starts_with("alias.")
        || k.starts_with("include.")
        || k.starts_with("includeif.")
        || k.starts_with("pager.")
        || k.starts_with("credential.")
        || k.starts_with("filter.")
        || k.starts_with("trailer.")
        || k.starts_with("man.")
        || k.starts_with("browser.")
        || matches!(
            last,
            "sshcommand"
                | "update"
                | "pager"
                | "editor"
                | "gitproxy"
                | "askpass"
                | "helper"
                | "hookspath"
                | "fsmonitor"
                | "external"
                | "textconv"
                | "driver"
                | "command"
                | "cmd"
                | "program"
                | "uploadpack"
                | "receivepack"
                | "packobjectshook"
                | "templatedir"
                | "clean"
                | "smudge"
                | "process"
                | "vcs"
        )
}

/// The reason this git call reads code from config: `-c key=value` (also attached `-ckey=value`),
/// `--config-env=key=ENV`, `--exec-path=`, and `init|clone --template`.
fn git_config_code(c: &shell::SimpleCmd) -> Option<String> {
    if c.name() != "git" {
        return None;
    }
    let a = &c.argv;
    let bad = |k: &str, val: Option<&str>| {
        (git_key_runs_code(k) || val.is_some_and(|v| v.starts_with('!'))).then(|| {
            let lk = k.to_ascii_lowercase();
            let hint = if lk == "core.pager" || lk.starts_with("pager.") {
                " To turn paging off, use git --no-pager, which needs no config."
            } else {
                ""
            };
            format!("git -c or --config-env sets {k}, which makes git run a program or read another config file.{hint}")
        })
    };
    let key_val = |s: &str| {
        let (k, v) = s.split_once('=').unwrap_or((s, ""));
        (k.to_string(), v.to_string())
    };
    let mut i = 1;
    let mut sub = None;
    while i < a.len() {
        let w = a[i].as_str();
        if w == "-c" || w == "--config-env" {
            if let Some(s) = a.get(i + 1) {
                let (k, v) = key_val(s);
                if let Some(r) = bad(&k, (w == "-c").then_some(v.as_str())) {
                    return Some(r);
                }
            }
            i += 2;
        } else if let Some(s) = w.strip_prefix("--config-env=") {
            if let Some(r) = bad(&key_val(s).0, None) {
                return Some(r);
            }
            i += 1;
        } else if matches!(w, "-C" | "--git-dir" | "--work-tree" | "--namespace") {
            i += 2;
        } else if w == "--exec-path" || w.starts_with("--exec-path=") {
            return Some("git --exec-path= runs git subcommands from another folder".into());
        } else if w.starts_with("-c") && w.len() > 2 {
            let (k, v) = key_val(&w[2..]);
            if let Some(r) = bad(&k, Some(v.as_str())) {
                return Some(r);
            }
            i += 1;
        } else if w.starts_with('-') {
            i += 1;
        } else {
            sub = Some(i);
            break;
        }
    }
    let sub = sub?;
    if matches!(a[sub].as_str(), "init" | "clone")
        && a[sub + 1..]
            .iter()
            .any(|w| w == "--template" || w.starts_with("--template="))
    {
        return Some("git init or clone --template copies hooks and config from another folder into the new repo".into());
    }
    if a[sub] == "config" {
        if let Some(k) = git_config_sets_code(&a[sub + 1..]) {
            return Some(format!(
                "git config sets {k}, which makes git run a program or read another config file"
            ));
        }
    }
    None
}

/// The key when `git config ...` (any scope, --add, --replace-all, --file, or the newer
/// `git config set`) writes a value to a key that runs code (or a protocol.* key). Reading a
/// key (`--get`, a key with no value) or removing one returns None.
/// protocol.<name>.allow and protocol.allow turn on the ext:: and fd:: transports; protocol.version
/// only picks the wire version and is harmless.
fn protocol_override(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.starts_with("protocol.") && k != "protocol.version"
}

fn git_config_sets_code(args: &[String]) -> Option<String> {
    let mut pos: Vec<&str> = Vec::new();
    let mut read_only = false;
    let mut i = 0;
    while i < args.len() {
        let w = args[i].as_str();
        match w {
            "--get" | "--get-all" | "--get-regexp" | "--get-urlmatch" | "--get-color"
            | "--get-colorbool" | "--list" | "-l" | "--unset" | "--unset-all"
            | "--remove-section" | "--rename-section" => {
                read_only = true;
                i += 1;
            }
            "-f" | "--file" | "--blob" | "--type" | "--default" | "--comment" | "--value"
            | "--url" => i += 2,
            _ if w.starts_with('-') => i += 1,
            _ => {
                pos.push(w);
                i += 1;
            }
        }
    }
    let mut set = false;
    if let Some(first) = pos.first().copied() {
        match first {
            "set" => {
                set = true;
                pos.remove(0);
            }
            "get" | "list" | "unset" | "rename-section" | "remove-section" | "edit" => return None,
            _ => {}
        }
    }
    if read_only || !(set || pos.len() >= 2) {
        return None;
    }
    let key = pos.first()?;
    (git_key_runs_code(key) || protocol_override(key)).then(|| key.to_string())
}

/// Env names that change where git reads config or what it runs.
const GIT_ENV: [&str; 6] = [
    "XDG_CONFIG_HOME",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG",
];

/// Env names that make git (or gh) run a program of the caller's choosing. Denied when set for
/// git or gh. Editor and pager names are fine with a literal that runs nothing (see SAFE_PROGRAM).
const GIT_CODE_ENV: [&str; 21] = [
    "GIT_EDITOR",
    "GIT_SEQUENCE_EDITOR",
    "GIT_PAGER",
    "GIT_PROXY_COMMAND",
    "GIT_EXTERNAL_DIFF",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_EXEC_PATH",
    "GIT_TEMPLATE_DIR",
    "GIT_ALLOW_PROTOCOL",
    "GIT_SSH_VARIANT",
    "GIT_TRACE2_EVENT",
    "EDITOR",
    "VISUAL",
    "PAGER",
    "BROWSER",
    "GH_EDITOR",
    "GH_PAGER",
    "GH_BROWSER",
];

/// Values for editor and pager env that run nothing of the agent's choosing.
const SAFE_PROGRAM: [&str; 6] = ["", "cat", "true", ":", "false", "less"];

fn code_env_value_ok(name: &str, value: &str) -> bool {
    matches!(
        name,
        "GIT_EDITOR"
            | "GIT_SEQUENCE_EDITOR"
            | "GIT_PAGER"
            | "EDITOR"
            | "VISUAL"
            | "PAGER"
            | "GH_EDITOR"
            | "GH_PAGER"
    ) && SAFE_PROGRAM.contains(&value.trim_matches(|c| c == '\'' || c == '"'))
}

/// A word naming mikro-orm's CLI: the bin, the esm bin, or the package, with or without a
/// version, a folder prefix (node_modules/.bin/) or --package=.
fn is_mikro(w: &str) -> bool {
    let w = w.trim_start_matches("--package=");
    let bare = match w.strip_prefix('@') {
        Some(rest) => format!("@{}", rest.split('@').next().unwrap_or("")),
        None => w.split('@').next().unwrap_or("").to_string(),
    };
    let base = if bare.starts_with('@') {
        bare.as_str()
    } else {
        bare.rsplit('/').next().unwrap_or("")
    };
    matches!(base, "mikro-orm" | "mikro-orm-esm" | "@mikro-orm/cli")
}

/// A word that names a git remote helper transport (ext::, fd::, or any other helper::).
fn is_helper_url(w: &str) -> bool {
    let Some((scheme, _)) = w.split_once("::") else {
        return false;
    };
    !scheme.is_empty()
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// The word index of the git subcommand (after global options), if any.
fn git_subcommand_at(a: &[String]) -> Option<usize> {
    let mut i = 1;
    while i < a.len() {
        let w = a[i].as_str();
        if matches!(
            w,
            "-c" | "-C" | "--config-env" | "--git-dir" | "--work-tree" | "--namespace"
        ) {
            i += 2;
        } else if w.starts_with('-') {
            i += 1;
        } else {
            return Some(i);
        }
    }
    None
}

/// Git command-line forms that run a program or open a remote helper: difftool or mergetool
/// with -x, --extcmd or a tool choice, rebase --exec, --upload-pack and --receive-pack,
/// `protocol.*.allow` overrides, and ext:: or fd:: (any helper::) URLs. Round 14.
fn git_argv_code(c: &shell::SimpleCmd) -> Option<(Permission, String)> {
    if c.name() != "git" {
        return None;
    }
    let a = &c.argv;
    let deny = |m: &str| {
        Some((Permission::Deny, format!("{m}. It is never run from an agent step; the owner runs it by hand if it is wanted.")))
    };
    // A helper URL matters only where git reads a URL (not a path, a commit message or a -S term).
    let url_sub = git_subcommand_at(a).map(|i| a[i].as_str());
    if matches!(
        url_sub,
        Some(
            "clone"
                | "fetch"
                | "pull"
                | "push"
                | "ls-remote"
                | "remote"
                | "submodule"
                | "archive"
                | "config"
        )
    ) {
        if let Some(w) = a.iter().skip(1).find(|w| is_helper_url(w)) {
            return deny(&format!("git is given the remote helper URL {w}, which runs a program (ext::) or reads a file descriptor (fd::)"));
        }
    }
    // protocol.* only as a config key: after -c or --config-env, as -c<key>, or after git config.
    let config_at = git_subcommand_at(a).filter(|s| a[*s] == "config");
    if a.iter().enumerate().skip(1).any(|(i, w)| {
        let l = w.to_ascii_lowercase();
        let key = if a[i - 1] == "-c" || a[i - 1] == "--config-env" {
            l.as_str()
        } else if let Some(k) = l.strip_prefix("--config-env=") {
            k
        } else if let Some(k) = l.strip_prefix("-c").filter(|k| !k.is_empty()) {
            k
        } else if config_at.is_some_and(|s| i > s) {
            l.as_str()
        } else {
            return false;
        };
        protocol_override(key.split('=').next().unwrap_or(key))
    }) {
        return deny(
            "git sets a protocol.*.allow override, which turns on the ext:: and fd:: transports",
        );
    }
    let sub = git_subcommand_at(a)?;
    let rest = &a[sub + 1..];
    let any = |f: &dyn Fn(&str) -> bool| rest.iter().any(|w| f(w));
    match a[sub].as_str() {
        "difftool" | "mergetool"
            if any(&|w| {
                matches!(w, "-x" | "--extcmd" | "-t" | "--tool")
                    || w.starts_with("--extcmd=")
                    || w.starts_with("--tool=")
                    || (w.starts_with("-x") || w.starts_with("-t")) && !w.starts_with("--")
            }) =>
        {
            return deny("git difftool or mergetool with -x, --extcmd or -t runs a program of the caller's choosing");
        }
        "rebase" | "filter-branch"
            if any(&|w| {
                w == "-x"
                    || w == "--exec"
                    || w.starts_with("--exec=")
                    || (a[sub] == "filter-branch" && w.starts_with("--") && w.ends_with("-filter"))
            }) =>
        {
            return deny(
                "git rebase --exec and filter-branch run a command of the caller's choosing",
            );
        }
        "grep"
            if any(&|w| {
                w == "-O"
                    || w.starts_with("-O") && w.len() > 2
                    || w.starts_with("--open-files-in-pager")
            }) =>
        {
            return deny("git grep -O opens matches in a program of the caller's choosing");
        }
        "bisect" if rest.first().map(String::as_str) == Some("run") => {
            return Some((
                Permission::Ask,
                "git bisect run runs a command at every step. Ask the owner.".into(),
            ));
        }
        "submodule" if rest.iter().any(|w| w == "foreach") => {
            return Some((
                Permission::Ask,
                "git submodule foreach runs a command in every submodule. Ask the owner.".into(),
            ));
        }
        _ => {}
    }
    if any(&|w| {
        w.starts_with("--upload-pack")
            || w.starts_with("--receive-pack")
            || w.starts_with("--exec=")
            || (a[sub] == "clone" && w == "-u")
            || (a[sub] == "ls-remote"
                && (w == "-u" || (w.starts_with("-u") && !w.starts_with("--"))))
    }) {
        return deny(
            "git --upload-pack, --receive-pack or --exec runs a program named on the command line",
        );
    }
    None
}

fn is_git_env(name: &str) -> bool {
    GIT_ENV.contains(&name)
        || name.starts_with("GIT_CONFIG_KEY_")
        || name.starts_with("GIT_CONFIG_VALUE_")
}

/// Round 13: git forms that run code from config, git env that moves its config, more
/// data-wiping tools, and SQL taken from a variable.
fn round13_problems(simple: &[shell::SimpleCmd]) -> Vec<(Permission, String)> {
    let mut out = Vec::new();
    let runs_git = simple.iter().any(|c| c.name() == "git");
    let runs_git_or_gh = simple.iter().any(|c| matches!(c.name(), "git" | "gh"));
    let mut env_hit: Option<String> = None;
    let mut code_env: Option<String> = None;
    for c in simple {
        let name = c.name();
        if let Some(why) = git_config_code(c) {
            out.push((Permission::Deny, format!("{why}. It is never run from an agent step; the owner sets it by hand if it is wanted.")));
        }
        if let Some((perm, why)) = git_argv_code(c) {
            out.push((perm, why));
        }
        let assigned = c.assigns.iter().filter_map(|a| a.split_once('='));
        let exported = c
            .argv
            .iter()
            .skip(1)
            .filter(|_| matches!(name, "export" | "declare" | "typeset" | "setenv"))
            .filter_map(|a| a.split_once('='));
        for (n, v) in assigned.chain(exported) {
            if is_git_env(n) {
                env_hit = Some(n.to_string());
            }
            if GIT_CODE_ENV.contains(&n) && !code_env_value_ok(n, v) {
                code_env = Some(n.to_string());
            }
        }
        let rest: Vec<&str> = c
            .argv
            .iter()
            .skip(1)
            .map(String::as_str)
            .filter(|w| !w.starts_with('-'))
            .collect();
        if name == "loginctl" && rest.first() == Some(&"enable-linger") {
            out.push((Permission::Ask, "loginctl enable-linger lets user services run after logout, outside the guard. Ask the owner.".into()));
        }
        if matches!(name, "mongosh" | "mongo") {
            let low = c.argv.join(" ").to_ascii_lowercase();
            if low.contains("--eval")
                && ["drop", "deletemany", "remove("]
                    .iter()
                    .any(|k| low.contains(k))
            {
                out.push((Permission::Ask, "mongosh --eval runs a drop, deleteMany or remove. Only the owner runs destructive database commands.".into()));
            }
        }
        if matches!(name, "redis-cli" | "valkey-cli")
            && c.argv
                .iter()
                .any(|w| matches!(w.to_ascii_lowercase().as_str(), "flushall" | "flushdb"))
        {
            out.push((
                Permission::Ask,
                "redis-cli FLUSHALL or FLUSHDB deletes every key. Only the owner runs it.".into(),
            ));
        }
        let runner = matches!(
            name,
            "npx" | "bunx" | "pnpx" | "pnpm" | "npm" | "yarn" | "bun" | "deno"
        );
        let names_mikro = is_mikro(name) || (runner && c.argv.iter().skip(1).any(|w| is_mikro(w)));
        if names_mikro
            && c.argv
                .iter()
                .skip(1)
                .any(|w| w.starts_with("migration:") || w.starts_with("schema:"))
        {
            out.push((Permission::Ask, "mikro-orm runs a migration or schema change. Only the owner runs those on shared databases.".into()));
        }
        if name == "dotnet" {
            let w: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
            if let Some(p) = w.iter().position(|x| *x == "ef") {
                if w[p + 1..]
                    .windows(2)
                    .any(|x| x[0] == "database" && matches!(x[1], "update" | "drop"))
                {
                    out.push((Permission::Ask, "dotnet ef database update or drop changes a database. Only the owner runs it on shared databases.".into()));
                }
            }
        }
        if matches!(name, "npm" | "pnpm" | "bun" | "yarn") {
            let mut w = rest.iter().copied();
            let mut first = w.next();
            if matches!(first, Some("run" | "run-script" | "exec")) {
                first = w.next();
            }
            if let Some(s) = first {
                if s.starts_with("db:") || s.starts_with("db-") || s.contains("migrate") {
                    out.push((Permission::Ask, format!("{name} runs the script {s}, which looks like a database migration or reset. Only the owner runs those.")));
                }
            }
        }
        if [
            "psql",
            "pgcli",
            "usql",
            "mysql",
            "mariadb",
            "sqlite3",
            "sqlcmd",
            "cockroach",
        ]
        .contains(&name)
            && c.argv
                .iter()
                .skip(1)
                .any(|w| w.contains('$') && !w.contains("$("))
        {
            out.push((Permission::Ask, "a SQL client takes its SQL, file or target from a variable, so the guard cannot read the statement. Ask the owner.".into()));
        }
    }
    if runs_git_or_gh {
        if let Some(n) = code_env {
            out.push((Permission::Deny, format!("{n} is set for git or gh, and it names a program they run (an editor, pager, proxy, ssh or askpass command). It is never set from an agent step.")));
        }
    }
    if runs_git {
        if let Some(n) = env_hit {
            out.push((Permission::Ask, format!("{n} is set for git, and it moves the config git reads or the program it runs. Ask the owner.")));
        }
    }
    out
}

/// kojo init that writes (not --dry-run or --json).
fn runs_kojo_init(c: &shell::SimpleCmd) -> bool {
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    shell::is_kojo(c.name())
        && rest.iter().find(|w| !w.starts_with('-')) == Some(&"init")
        && !rest
            .iter()
            .any(|w| matches!(*w, "--dry-run" | "--json" | "--help" | "-h"))
}

/// Paths kojo init writes, so an approved kojo init keeps them (only through the binary).
pub const INIT_WRITES: [&str; 8] = [
    "kojo.json",
    ".mcp.json",
    ".cursor/mcp.json",
    ".claude/settings.local.json",
    ".cursor/hooks.json",
    ".gitignore",
    "agents.md",
    "docs/decisions",
];

/// p sits directly in a PATH directory.
fn on_path_dir(p: &Path) -> bool {
    let Some(dir) = p.parent() else {
        return false;
    };
    let dir = canonical(&lexical(dir));
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty() && Path::new(d).is_absolute())
        .any(|d| canonical(Path::new(d)) == dir)
}

/// p is a file git tracks in this repo (a repo script, not a dropped binary).
fn tracked_in_repo(p: &Path, paths: &Paths) -> bool {
    let Some(root) = paths.repo_root.as_deref() else {
        return false;
    };
    let c = canonical(&lexical(p));
    let Ok(rel) = c.strip_prefix(&paths.root) else {
        return false;
    };
    let rel = rel.to_string_lossy().to_string();
    !rel.is_empty() && crate::git::git_ok(root, &["ls-files", "--error-unmatch", "--", &rel])
}

fn destructive_sql(text: &str) -> bool {
    use std::sync::OnceLock;
    static RX: OnceLock<(Regex, Regex, Regex)> = OnceLock::new();
    let (bad, upd, wh) = RX.get_or_init(|| {
        (
            Regex::new(r"(?i)\b(delete\s+from|truncate\b|drop\s+(table|database|schema|index|view|role|user|extension|function|trigger|policy|type|sequence|column|constraint)|alter\s+table\s+\S+\s+drop)\b").unwrap(),
            Regex::new(r"(?i)\bupdate\s+\S+\s+set\b").unwrap(),
            Regex::new(r"(?i)\bwhere\b").unwrap(),
        )
    });
    text.split(';')
        .any(|stmt| bad.is_match(stmt) || (upd.is_match(stmt) && !wh.is_match(stmt)))
}

/// Destructive database commands: SQL that deletes, drops, truncates or updates without WHERE
/// through a SQL client, and migration or reset commands. Remote targets (supabase --linked,
/// --db-url, --project-ref) are the owner's alone; local ones ask.
fn db_problems(simple: &[shell::SimpleCmd], paths: &Paths) -> Vec<(Permission, String)> {
    const CLIENTS: [&str; 8] = [
        "psql",
        "pgcli",
        "usql",
        "mysql",
        "mariadb",
        "sqlite3",
        "sqlcmd",
        "cockroach",
    ];
    let mut out = Vec::new();
    if simple.iter().any(|c| CLIENTS.contains(&c.name())) {
        let mut texts: Vec<String> = simple.iter().flat_map(|c| c.argv.iter().cloned()).collect();
        // -f file, and < file: read the file when it is small.
        for c in simple.iter().filter(|c| CLIENTS.contains(&c.name())) {
            let mut files: Vec<String> = c
                .argv
                .windows(2)
                .filter(|w| matches!(w[0].as_str(), "-f" | "--file" | "-i" | "--input"))
                .map(|w| w[1].clone())
                .collect();
            files.extend(
                c.redirects
                    .iter()
                    .filter(|r| !r.writes())
                    .map(|r| r.target.clone()),
            );
            for f in files {
                let p = if Path::new(&f).is_absolute() {
                    PathBuf::from(&f)
                } else {
                    paths.root.join(&f)
                };
                if std::fs::metadata(&p).is_ok_and(|m| m.len() < 2_000_000) {
                    if let Ok(t) = std::fs::read_to_string(&p) {
                        texts.push(t);
                    }
                }
            }
        }
        if texts.iter().any(|t| destructive_sql(t)) {
            out.push((Permission::Ask, "a SQL client runs a statement that deletes, drops, truncates or updates without WHERE. Only the owner runs destructive SQL.".into()));
        }
    }
    for c in simple {
        let words: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        let at = |tool: &str| words.iter().position(|w| shell::basename(w) == tool);
        let remote = words.iter().any(|w| {
            matches!(*w, "--linked" | "--db-url" | "--project-ref")
                || w.starts_with("--db-url=")
                || w.starts_with("--project-ref=")
        });
        if let Some(i) = at("supabase") {
            let rest: Vec<&str> = words[i + 1..]
                .iter()
                .copied()
                .filter(|w| !w.starts_with('-'))
                .collect();
            let sub: Vec<&str> = rest.iter().take(2).copied().collect();
            let db_change = matches!(
                sub.as_slice(),
                ["db", "reset"]
                    | ["db", "push"]
                    | ["db", "remote"]
                    | ["migration", "up"]
                    | ["migration", "repair"]
                    | ["migration", "squash"]
            );
            if db_change {
                let perm = if remote {
                    Permission::Deny
                } else {
                    Permission::Ask
                };
                out.push((perm, format!("supabase {} changes a database. Staging and prod migrations and resets are the owner's alone; a local one asks.", sub.join(" "))));
            }
        }
        for (tool, subs) in [
            ("prisma", &["migrate", "db"][..]),
            ("drizzle-kit", &["push", "drop", "migrate"][..]),
            (
                "knex",
                &[
                    "migrate:rollback",
                    "migrate:latest",
                    "migrate:up",
                    "migrate:down",
                ][..],
            ),
            (
                "sequelize",
                &["db:migrate", "db:drop", "db:migrate:undo"][..],
            ),
            (
                "rails",
                &[
                    "db:drop",
                    "db:reset",
                    "db:schema:load",
                    "db:migrate:reset",
                    "db:setup",
                ][..],
            ),
            (
                "rake",
                &[
                    "db:drop",
                    "db:reset",
                    "db:schema:load",
                    "db:migrate:reset",
                    "db:setup",
                ][..],
            ),
        ] {
            if let Some(i) = at(tool) {
                if words[i + 1..].iter().any(|w| subs.contains(w)) {
                    out.push((
                        Permission::Ask,
                        format!(
                            "{tool} runs a database migration or reset. Only the owner runs those."
                        ),
                    ));
                }
            }
        }
        // Round 12: more migration and reset tools. A pattern ending in '*' is a prefix.
        for (tool, pats) in [
            (
                "manage.py",
                &["flush", "migrate", "reset_db", "sqlflush"][..],
            ),
            ("sequelize", &["db:*"][..]),
            ("sequelize-cli", &["db:*"][..]),
            ("atlas", &["apply"][..]),
            ("knex", &["migrate:*", "seed:run"][..]),
            ("rails", &["db:*"][..]),
            ("rake", &["db:*"][..]),
            (
                "mix",
                &["ecto.migrate", "ecto.rollback", "ecto.drop", "ecto.reset"][..],
            ),
            ("artisan", &["migrate*", "db:wipe", "db:seed"][..]),
            ("alembic", &["upgrade", "downgrade"][..]),
            ("flyway", &["migrate", "clean", "repair", "undo"][..]),
            ("liquibase", &["update*", "rollback*", "drop-all"][..]),
            ("dbmate", &["up", "down", "drop", "migrate", "rollback"][..]),
            ("goose", &["up*", "down*", "reset", "redo"][..]),
            (
                "typeorm",
                &[
                    "migration:run",
                    "migration:revert",
                    "schema:drop",
                    "schema:sync",
                ][..],
            ),
        ] {
            let hit = |w: &str| {
                pats.iter().any(|p| match p.strip_suffix('*') {
                    Some(pre) => w.starts_with(pre),
                    None => w == *p,
                })
            };
            if let Some(i) = at(tool) {
                if words[i + 1..].iter().any(|w| hit(w)) {
                    out.push((
                        Permission::Ask,
                        format!("{tool} runs a database migration, reset or schema apply. Only the owner runs those on shared databases."),
                    ));
                }
            }
        }
        if matches!(c.name(), "dropdb" | "dropuser" | "dropdb.exe") {
            out.push((
                Permission::Ask,
                "dropdb and dropuser delete a database or role. Only the owner runs them.".into(),
            ));
        }
    }
    out
}

/// Text that names the guard's per-user state dir or the variables that move it.
fn touches_guard_state(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    let root = crate::post_guard::state_root()
        .to_string_lossy()
        .to_ascii_lowercase();
    [
        ".local/state/kojo",
        "kojo/guard",
        "kojo_state_dir",
        "xdg_state_home",
        "kojo-guard-seen",
        // Round 36 (N201-D): the shared list of commits agent steps pushed.
        "kojo-step-pushed",
        // Round 37: the signed note of the last accept.
        "kojo-accepted",
    ]
    .iter()
    .any(|m| t.contains(m))
        || (root.len() > 4 && t.contains(&root))
}

/// patch, git apply or git am.
fn is_patch_cmd(c: &shell::SimpleCmd) -> bool {
    let name = c.name();
    name == "patch"
        || (name == "git" && {
            let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
            matches!(rest.get(git_sub_index(&rest)), Some(&"apply") | Some(&"am"))
        })
}

/// Repo-relative lowercase paths a hook input names: Write/Edit file paths, and every word and
/// redirect target of its commands. The after-command check uses this to keep only the
/// protected paths an approved (ask) command named.
pub fn named_paths(raw: &str, repo_root: &Path) -> Vec<String> {
    let paths = Paths::new(Some(repo_root));
    let (cmds, files) = input_leaves(raw);
    let mut out: Vec<String> = files.iter().map(|f| paths.resolve("", f)).collect();
    for c in cmds.iter().flat_map(|c| shell::parse(c)) {
        if runs_kojo_init(&c) {
            out.extend(INIT_WRITES.iter().map(|s| s.to_string()));
            out.push(".kojo/routines".into());
        }
        for w in c.argv.iter().skip(1).filter(|w| !w.starts_with('-')) {
            out.push(paths.resolve("", w));
        }
        for r in &c.redirects {
            out.push(paths.resolve("", &r.target));
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

/// Read-only steps that cannot swap a file a later step reads.
fn read_only_step(c: &shell::SimpleCmd) -> bool {
    !c.redirects.iter().any(|r| r.writes())
        && matches!(
            c.name(),
            "" | "cd"
                | "pushd"
                | "popd"
                | "pwd"
                | "ls"
                | "cat"
                | "echo"
                | "printf"
                | "true"
                | ":"
                | "test"
                | "["
                | "grep"
                | "head"
                | "tail"
                | "wc"
                | "less"
                | "file"
                | "stat"
        )
}

/// Where an extract or a recursive copy lands: tar/bsdtar -x (-C), unzip (-d), cpio -i (-D),
/// 7z x/e (-o), cp -r/-a, rsync -r/-a and mv (the last word or -t).
fn extract_dest(c: &shell::SimpleCmd) -> Option<String> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let val = |longs: &[&str], short: &str| -> Option<String> {
        for (i, w) in rest.iter().enumerate() {
            for l in longs {
                if *w == *l {
                    return rest.get(i + 1).map(|s| s.to_string());
                }
                if let Some(v) = w.strip_prefix(&format!("{l}=")) {
                    return Some(v.to_string());
                }
            }
            if *w == short {
                return rest.get(i + 1).map(|s| s.to_string());
            }
            if short.len() == 2 && w.starts_with(short) && w.len() > 2 && !w.starts_with("--") {
                return Some(w[2..].to_string());
            }
        }
        None
    };
    let has_short = |letters: &[char]| {
        rest.iter().any(|w| {
            w.starts_with('-')
                && !w.starts_with("--")
                && w[1..].chars().any(|c| letters.contains(&c))
        })
    };
    let last_word = || {
        rest.iter()
            .rev()
            .find(|w| !w.starts_with('-'))
            .map(|s| s.to_string())
    };
    match name {
        "tar" | "bsdtar" | "gtar" => {
            let first_bundle = rest
                .first()
                .is_some_and(|w| !w.starts_with('-') && w.contains('x'));
            let x = first_bundle
                || has_short(&['x'])
                || rest.iter().any(|w| matches!(*w, "--extract" | "--get"));
            x.then(|| val(&["--directory"], "-C").unwrap_or_else(|| ".".into()))
        }
        "unzip" => {
            let list = rest
                .iter()
                .any(|w| matches!(*w, "-l" | "-t" | "-v" | "-Z" | "-p"));
            (!list).then(|| val(&[], "-d").unwrap_or_else(|| ".".into()))
        }
        "cpio" => (has_short(&['i']) || rest.contains(&"--extract"))
            .then(|| val(&["--directory"], "-D").unwrap_or_else(|| ".".into())),
        "7z" | "7za" | "7zz" | "7zr" => matches!(rest.first(), Some(&"x") | Some(&"e"))
            .then(|| val(&[], "-o").unwrap_or_else(|| ".".into())),
        "cp" | "rsync" => {
            let rec = has_short(&['r', 'R', 'a'])
                || rest
                    .iter()
                    .any(|w| matches!(*w, "--recursive" | "--archive"));
            if !rec {
                return None;
            }
            val(&["--target-directory"], "-t").or_else(last_word)
        }
        "mv" => val(&["--target-directory"], "-t").or_else(last_word),
        _ => None,
    }
}

fn writes_paths(c: &shell::SimpleCmd) -> bool {
    let name = c.name();
    if c.argv.is_empty() {
        return false;
    }
    let rest = c.argv.get(1..).unwrap_or(&[]);
    let has = |f: &str| {
        rest.iter()
            .any(|w| w == f || w.starts_with(&format!("{f}=")))
    };
    match name {
        n if PATH_WRITERS.contains(&n) => true,
        "bun" | "deno" | "tar" | "unzip" | "cpio" => true,
        "sed" | "gsed" => rest.iter().any(|w| {
            w.strip_prefix("--i")
                .is_some_and(|r| "n-place".starts_with(r.split('=').next().unwrap_or("")))
                || (w.starts_with('-') && !w.starts_with("--") && w.contains('i'))
        }),
        "awk" | "gawk" => rest.iter().any(|w| w == "inplace" || w.contains("inplace")),
        "find" => rest.iter().any(|w| FIND_ACTIONS.contains(&w.as_str())),
        "curl" => {
            has("-o") || has("--output") || rest.iter().any(|w| w.starts_with("-o") && w.len() > 2)
        }
        "wget" => has("-O") || has("--output-document"),
        "git" => shell::git_call(&c.argv)
            .sub
            .is_some_and(|s| GIT_WRITERS.contains(&s.as_str())),
        _ => false,
    }
}

/// Config keys that can reroute or hide a push (`remote.origin.push`, `alias.p`, `push.default`,
/// `url.x.insteadOf`). Takes `key` or `key=value`.
fn risky_git_key(k: &str) -> bool {
    let l = k.trim_start_matches(['"', '\'']).to_ascii_lowercase();
    ["remote.", "alias.", "push.", "url."]
        .iter()
        .any(|p| l.starts_with(p))
}

fn git_env_assign(a: &str) -> bool {
    let k = a.split('=').next().unwrap_or("");
    k.starts_with("GIT_CONFIG_") || k == "GIT_DIR" && a.contains("hooks")
}

/// Brace expansion such as .git{hub,x} or a{1..3}.
fn has_brace(w: &str) -> bool {
    w.find('{')
        .and_then(|i| w[i..].find('}').map(|j| &w[i..i + j]))
        .is_some_and(|inner| inner.contains(',') || inner.contains(".."))
}

/// Why a write target is hidden from the guard (glob, variable, brace expansion), if it is.
fn unseen_target(t: &str) -> Option<String> {
    (t.contains(['*', '?', '[']) || has_var(t) || has_brace(t)).then(|| {
        format!("a path the guard cannot see ({t}: a glob, variable or brace expansion). Name the path.")
    })
}

fn has_var(w: &str) -> bool {
    let b = w.as_bytes();
    b.windows(2)
        .any(|p| p[0] == b'$' && (p[1].is_ascii_alphabetic() || matches!(p[1], b'_' | b'{' | b'(')))
}

/// The files a sed script writes (`w file`, `W file`, `s/../../w file`), whether it runs a
/// shell command (`e`, the s///e flag), and weaker candidates. The script is walked command by
/// command (addresses, s and y bodies, a/i/c text are skipped properly), not split on ';', and
/// a file name runs to the end of the line, so the whole rest, the part before a ';' and the
/// part without a closing '}' are all returned. The weak list is every spot that could be a w
/// command in a script the walk may have misread; it is only checked against protected paths.
/// Text parsing is a first line of defence; the post step is the backstop. Rounds 15 and 16.
fn sed_script_writes(script: &str) -> (Vec<String>, Vec<String>, bool) {
    let b: Vec<char> = script.chars().collect();
    let n = b.len();
    let mut out: Vec<String> = Vec::new();
    let mut runs = false;
    let eol = |mut j: usize| {
        // End of line; a backslash escapes the newline (a/i/c continue, a name does not need it).
        while j < n && b[j] != '\n' {
            if b[j] == '\\' {
                j += 1;
            }
            j += 1;
        }
        j.min(n)
    };
    // After the opening delimiter: the index just past the closing one.
    let skip = |mut j: usize, d: char| {
        while j < n {
            if b[j] == '\\' {
                j += 2;
                continue;
            }
            if b[j] == d {
                return j + 1;
            }
            j += 1;
        }
        n
    };
    let add_file = |from: usize, end: usize, out: &mut Vec<String>| {
        let whole: String = b[from.min(end)..end].iter().collect();
        let whole = whole.trim().to_string();
        for cand in [
            whole.clone(),
            whole.trim_end_matches(['}', ' ', '\t']).to_string(),
            whole.split(';').next().unwrap_or("").trim().to_string(),
            whole
                .split(';')
                .next()
                .unwrap_or("")
                .trim_end_matches(['}', ' ', '\t'])
                .to_string(),
        ] {
            if !cand.is_empty() && !out.contains(&cand) {
                out.push(cand);
            }
        }
    };
    let mut i = 0;
    while i < n {
        while i < n && matches!(b[i], ' ' | '\t' | '\n' | ';' | '{' | '}') {
            i += 1;
        }
        if i >= n {
            break;
        }
        // Addresses: numbers, $, ranges, steps, /re/ and \cREc (with I and M), then ! and blanks.
        loop {
            if i >= n {
                break;
            }
            match b[i] {
                '0'..='9' | '$' | ',' | '~' | '+' | '!' | ' ' | '\t' => i += 1,
                '/' | '\\' => {
                    let d = if b[i] == '/' {
                        i += 1;
                        '/'
                    } else {
                        let Some(d) = b.get(i + 1).copied() else {
                            i = n;
                            break;
                        };
                        i += 2;
                        d
                    };
                    i = skip(i, d);
                    while i < n && matches!(b[i], 'I' | 'M') {
                        i += 1;
                    }
                }
                _ => break,
            }
        }
        if i >= n || matches!(b[i], '{' | '}' | ';' | '\n') {
            continue;
        }
        let c = b[i];
        i += 1;
        match c {
            'w' | 'W' => {
                let end = eol(i);
                add_file(i, end, &mut out);
                i = end;
            }
            'e' => {
                runs = true;
                i = eol(i);
            }
            's' => {
                let Some(d) = b.get(i).copied() else { break };
                i = skip(skip(i + 1, d), d);
                while i < n {
                    match b[i] {
                        '0'..='9' | 'g' | 'p' | 'i' | 'I' | 'm' | 'M' => i += 1,
                        'e' => {
                            runs = true;
                            i += 1;
                        }
                        'w' => {
                            let end = eol(i + 1);
                            add_file(i + 1, end, &mut out);
                            i = end;
                            break;
                        }
                        _ => break,
                    }
                }
            }
            'y' => {
                let Some(d) = b.get(i).copied() else { break };
                i = skip(skip(i + 1, d), d);
            }
            'a' | 'i' | 'c' | 'r' | 'R' | '#' => i = eol(i),
            // A label ends at a blank, ';', '}' or the line end; the next command may follow it.
            ':' | 'b' | 't' | 'T' | 'v' => {
                while i < n && matches!(b[i], ' ' | '\t') {
                    i += 1;
                }
                while i < n && !matches!(b[i], ' ' | '\t' | ';' | '\n' | '}') {
                    i += 1;
                }
            }
            'l' | 'L' | 'q' | 'Q' => {
                while i < n && (b[i].is_ascii_digit() || matches!(b[i], ' ' | '\t')) {
                    i += 1;
                }
            }
            _ => {}
        }
    }
    // Weak candidates: anything after a w that follows a separator, address end or flag.
    let mut weak: Vec<String> = Vec::new();
    for (k, ch) in b.iter().enumerate() {
        if !matches!(ch, 'w' | 'W') {
            continue;
        }
        let before = if k == 0 { ';' } else { b[k - 1] };
        if !(matches!(
            before,
            '/' | ';'
                | '{'
                | '}'
                | '!'
                | '\n'
                | ','
                | '$'
                | 'g'
                | 'p'
                | 'i'
                | 'I'
                | 'm'
                | 'M'
                | 'e'
        ) || before.is_ascii_digit())
        {
            continue;
        }
        let mut w2 = Vec::new();
        add_file(k + 1, eol(k + 1), &mut w2);
        for f in w2 {
            if !out.contains(&f) && !weak.contains(&f) {
                weak.push(f);
            }
        }
    }
    (out, weak, runs)
}

/// For sed and gsed: (files its scripts write, weak candidates, it runs a shell command, a
/// script the guard cannot read). Scripts come from -e/--expression, -f/--file (read when
/// readable), or the first non-option word. Short flags are scanned as clusters (-ne, -nf, -sf,
/// -nEf): e and f take the rest of the word or the next word, l takes a number that is skipped,
/// i ends the cluster (a backup suffix).
fn sed_writes(c: &shell::SimpleCmd, cwd: &Path) -> (Vec<String>, Vec<String>, bool, bool) {
    let rest = c.argv.get(1..).unwrap_or(&[]);
    let mut scripts: Vec<String> = Vec::new();
    let mut unseen = false;
    let mut explicit = false;
    let mut i = 0;
    let mut first_word = None;
    let mut files: Vec<String> = Vec::new();
    let mut only_words = false;
    let read_script_file = |f: Option<String>, scripts: &mut Vec<String>, unseen: &mut bool| {
        // stdin, a device or a /proc fd is whatever the pipe feeds it: never readable here.
        let special = f.as_deref().is_some_and(|f| {
            f == "-"
                || f.starts_with("/dev/")
                || f.starts_with("/proc/")
                || f.contains("/proc/self/")
        });
        match f
            .filter(|_| !special)
            .map(|f| cwd.join(f))
            .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
            .and_then(|p| std::fs::read_to_string(p).ok())
        {
            Some(s) => scripts.push(s),
            None => *unseen = true,
        }
    };
    while i < rest.len() {
        let w = rest[i].as_str();
        if only_words || !w.starts_with('-') || w == "-" {
            if first_word.is_none() {
                first_word = Some(w.to_string());
            }
            i += 1;
        } else if w == "--" {
            only_words = true;
            i += 1;
        } else if let Some(long) = w.strip_prefix("--") {
            let (name, val) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            i += 1;
            // getopt_long takes any unambiguous prefix: --expr, --fil, --line.
            let name = [("expression", 1), ("file", 2), ("line-length", 1)]
                .iter()
                .find(|(full, min)| name.len() >= *min && full.starts_with(name))
                .map(|(full, _)| *full)
                .unwrap_or(name);
            match name {
                "expression" => {
                    explicit = true;
                    match val {
                        Some(v) => scripts.push(v),
                        None => {
                            scripts.extend(rest.get(i).cloned());
                            i += 1;
                        }
                    }
                }
                "file" => {
                    explicit = true;
                    let f = match val {
                        Some(v) => Some(v),
                        None => {
                            i += 1;
                            rest.get(i - 1).cloned()
                        }
                    };
                    read_script_file(f, &mut scripts, &mut unseen);
                }
                "line-length" if val.is_none() => i += 1,
                _ => {}
            }
        } else {
            // A cluster of short flags.
            let chars: Vec<char> = w[1..].chars().collect();
            i += 1;
            let mut k = 0;
            while k < chars.len() {
                let c = chars[k];
                let tail: String = chars[k + 1..].iter().collect();
                match c {
                    'e' | 'f' | 'l' => {
                        let val = if tail.is_empty() {
                            i += 1;
                            rest.get(i - 1).cloned()
                        } else {
                            Some(tail)
                        };
                        match c {
                            'e' => {
                                explicit = true;
                                scripts.extend(val);
                            }
                            'f' => {
                                explicit = true;
                                read_script_file(val, &mut scripts, &mut unseen);
                            }
                            _ => {}
                        }
                        break;
                    }
                    'i' => break,
                    _ => k += 1,
                }
            }
        }
    }
    if !explicit {
        scripts.extend(first_word);
    }
    let mut weak = Vec::new();
    let mut runs = false;
    for s in &scripts {
        let (f, wk, r) = sed_script_writes(s);
        files.extend(f);
        weak.extend(wk);
        runs |= r;
    }
    (files, weak, runs, unseen)
}

/// A write command whose target the guard cannot see: a glob or variable in a path word, or
/// a find action that deletes or runs a writer.
fn unseen_path_writer(c: &shell::SimpleCmd) -> Option<String> {
    let name = c.name();
    let rest = c.argv.get(1..).unwrap_or(&[]);
    if name == "find" {
        let danger = rest.iter().enumerate().any(|(i, w)| match w.as_str() {
            "-delete" | "-fprint" | "-fprintf" | "-fls" => true,
            "-exec" | "-execdir" | "-ok" | "-okdir" => rest
                .get(i + 1)
                .is_some_and(|n| PATH_WRITERS.contains(&shell::basename(n))),
            _ => false,
        });
        if danger {
            return Some("find with a delete or write action touches paths the guard cannot see. Name the paths.".into());
        }
    }
    if name == "find" {
        return None; // -name patterns are globs by design; only its actions matter
    }
    let script_first = matches!(name, "sed" | "gsed" | "awk" | "gawk");
    let mut skipped = !script_first;
    let mut skip_next = false;
    for w in rest {
        if skip_next {
            skip_next = false;
            continue;
        }
        if script_first && matches!(w.as_str(), "-l" | "--line-length") {
            skip_next = true; // sed -l N: the number is not the script
            continue;
        }
        if w.starts_with('-') && !w.contains('/') {
            continue;
        }
        if !skipped {
            skipped = true;
            continue;
        }
        let val = w.split_once('=').map(|(_, v)| v).unwrap_or(w);
        if val.contains(['*', '?', '[']) || has_var(val) || has_brace(val) {
            return Some(format!(
                "{name} gets a glob or variable in a path ({w}), so the guard cannot see what it writes. Name the paths."
            ));
        }
    }
    None
}

/// Structured checks on every simple command (nested ones included).
fn structured(cmd: &str, paths: &Paths, v: &mut Verdicts) {
    let facts = Facts(paths.repo_root.as_deref());
    let mut cwd = String::new();
    let mut after_xargs = false;
    let mut earlier_writes = false;
    let mut prev_writes = false;
    let (mut pushes, mut commits, mut scripts) = (false, false, false);
    // Round 33 (N170): variables this command set from $! (a job it started).
    let mut bang = std::collections::BTreeSet::<String>::new();
    // Round 34 (N184): variables set to a literal number in this command.
    let mut lits = std::collections::BTreeMap::<String, String>::new();
    let arith = cmd.contains("$((") || cmd.contains("$[");
    for c in shell::parse(cmd) {
        for a in &c.assigns {
            if let Some((n, v)) = a.split_once('=') {
                if v == "$!" {
                    bang.insert(n.to_string());
                } else {
                    bang.remove(n);
                }
                if v.parse::<i64>().is_ok() || (v.starts_with('-') && !v.contains('$')) {
                    lits.insert(n.to_string(), v.to_string());
                } else {
                    lits.remove(n);
                }
            }
        }
        earlier_writes |= std::mem::take(&mut prev_writes);
        prev_writes = !read_only_step(&c);
        let name = c.name().to_string();
        if name == "git" {
            match shell::git_call(&c.argv).sub.as_deref() {
                Some("push") => pushes = true,
                // Round 32 (N142): any subcommand not known to leave commits alone (an alias,
                // a git-<name> helper on the PATH) counts as one that makes commits.
                Some(s) if !git_sub_makes_no_commits(s) => commits = true,
                _ => {}
            }
        }
        scripts |= runs_script_file(&c);
        // Round 33 (NEW-1b): objects in another folder hide commits from the guard.
        if c.assigns.iter().chain(c.argv.iter()).any(|w| {
            ["GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_OBJECT_DIRECTORY"]
                .iter()
                .any(|k| {
                    w.strip_prefix(k)
                        .is_some_and(|r| r.is_empty() || r.starts_with('='))
                })
        }) {
            v.add(Some((
                Permission::Deny,
                "GIT_ALTERNATE_OBJECT_DIRECTORIES and GIT_OBJECT_DIRECTORY put commits where the guard cannot read them; ask the owner".into(),
            )));
        }
        let fed_by_xargs = std::mem::take(&mut after_xargs);
        if shell::tool(&name) == "xargs" && c.argv.len() == 1 {
            after_xargs = true;
        }
        if c.argv.is_empty() {
            if c.assigns.iter().any(|a| shell::rc_env_assign(a)) {
                v.add(Some((Permission::Ask, "this assignment moves where curl and wget read their default config file, which can change any request".into())));
            }
            if c.assigns.iter().any(|a| git_env_assign(a)) {
                v.add(Some((Permission::Deny, "git config through the environment (GIT_CONFIG_*) can swap hooks; ask the owner.".into())));
            }
            // exec 0<file (or a bare stdin redirect) makes the shell read its commands from a file.
            if c.redirects
                .iter()
                .any(|r| matches!(r.op.trim_start_matches('0'), "<" | "<<" | "<<-" | "<<<"))
            {
                v.add(Some((Permission::Ask, "a stdin redirect without a command (exec 0<file) makes the shell read commands from a file, so they cannot be checked".into())));
            }
            // An assignment or a bare redirect (`> f`, `exec 3> f`): only the redirects matter.
            for r in c.redirects.iter().filter(|r| r.writes()) {
                if let Some(why) = unseen_target(&r.target) {
                    v.add(Some((
                        Permission::Ask,
                        format!("a redirect writes to {why}"),
                    )));
                }
                let rel = paths.resolve(&cwd, &r.target);
                v.add(
                    paths
                        .classify(&rel, true)
                        .map(|(p, why)| (p, format!("no shell writes here (redirect): {why}"))),
                );
            }
            continue;
        }
        if c.argv.first().is_some_and(|w| w.contains('$')) {
            v.add(Some((
                Permission::Ask,
                "the command name is computed (a variable or a substitution), so the guard cannot see what runs. Spell the command out.".into(),
            )));
        }
        if let Some(why) = shell::hidden_code_problem(&c) {
            v.add(Some((
                Permission::Ask,
                format!("{why}. Run the command directly."),
            )));
        }
        // Round 30 (M1): kill aimed at a process group or every process (pid 0 or below).
        if matches!(name.as_str(), "pkill" | "killall") && kills_by_user_or_all(&c.argv) {
            v.add(Some((
                Permission::Deny,
                format!("{name} by user or with a match-everything pattern signals every process of the user (the guard's own included); name the pids"),
            )));
        }
        if name == "pgrep" && pgrep_matches_all(&c.argv) {
            v.add(Some((
                Permission::Deny,
                "pgrep with a match-everything pattern lists every process of the user (the guard's own included); name the pids".into(),
            )));
        }
        if name == "systemd-run"
            && c.argv
                .iter()
                .any(|w| w == "--user" || w.starts_with("--user="))
        {
            v.add(Some((
                Permission::Deny,
                "systemd-run --user starts a job outside this session that the guard never sees end; ask the owner".into(),
            )));
        }
        // Round 32 (N2): replace refs change what a commit looks like to every git reader.
        if name == "git" {
            let sub = shell::git_call(&c.argv).sub;
            if sub.as_deref() == Some("replace")
                || c.argv.iter().any(|w| w.contains("refs/replace"))
            {
                v.add(Some((
                    Permission::Deny,
                    "git replace (and any refs/replace ref) changes what a commit looks like to git; ask the owner".into(),
                )));
            }
        }
        // Round 32 (low): kill fed by xargs gets pids the guard never sees.
        if name == "kill" && fed_by_xargs {
            v.add(Some((
                Permission::Deny,
                "xargs kill sends pids the guard cannot see (they could be 0 or -1); name the pids"
                    .into(),
            )));
        }
        // Round 32 (low): kill(-1) or kill(0) from interpreter code.
        if let Some(code) = interp_code(&c) {
            if code_kills_group(&code) {
                v.add(Some((
                    Permission::Deny,
                    format!("{name} code that signals pid 0 or below (a whole group or every process); name the pids"),
                )));
            }
        }
        if name == "kill" {
            // Round 35: a literal echo of -1, a negative pid or 0 is that pid (the parser shows
            // only $SUBST).
            // Round 36: only the text of the kill command itself, spaces folded, printf too.
            let echo_bad = kill_text_echoes_bad(cmd);
            let k = if echo_bad {
                KillPid::Group
            } else {
                kill_pids(&c.argv, &bang, &lits, arith)
            };
            match k {
                KillPid::Group => v.add(Some((
                    Permission::Deny,
                    "kill with a pid of 0 or below, a group, or a computed pid signals a whole process group or every process (the guard's own included); name the pids".into(),
                ))),
                KillPid::Unread => v.add(Some((
                    Permission::Ask,
                    "kill with a pid the guard cannot read; name the pid".into(),
                ))),
                KillPid::Plain => {}
            }
        }
        // Round 30 (low): xargs feeding git merge, pull or rebase hides what is merged.
        if fed_by_xargs && name == "git" {
            let rest: Vec<&str> = c.argv[1..].iter().map(String::as_str).collect();
            let sub = rest.get(git_sub_index(&rest)).copied().unwrap_or_default();
            if matches!(sub, "merge" | "pull" | "rebase") {
                v.add(Some((
                    Permission::Deny,
                    format!("xargs git {sub} hides what is merged; name the commit"),
                )));
            }
        }
        for chk in [
            shell::host_write_problem(&c),
            shell::base_problem(&c),
            shell::vcs_cli_problem(&c),
        ]
        .into_iter()
        .flatten()
        {
            v.add(Some(match chk {
                shell::Check::Ask(why) => (Permission::Ask, why.to_string()),
                shell::Check::Deny(why) => (Permission::Deny, why.to_string()),
            }));
        }
        if let Some(why) = shell::vcs_meta_problem(&c) {
            v.add(Some((Permission::Deny, why.to_string())));
        }
        if name == "<too-deep>" || name == "<too-long>" {
            v.add(Some((
                Permission::Deny,
                "the command nests too deep or is too long to check. Split it into plain steps."
                    .into(),
            )));
            continue;
        }
        for a in &c.assigns {
            if git_env_assign(a) {
                v.add(Some((Permission::Deny, "git config through the environment (GIT_CONFIG_*) can swap hooks; ask the owner.".into())));
            }
        }
        if (name == "export"
            || name == "declare"
            || name == "typeset"
            || name == "set"
            || name == "env")
            && c.argv.iter().any(|w| w.starts_with("GIT_CONFIG_"))
        {
            v.add(Some((
                Permission::Deny,
                "git config through the environment (GIT_CONFIG_*) can swap hooks; ask the owner."
                    .into(),
            )));
        }
        // Anything that moves where curl or wget read their default config file asks.
        if matches!(
            name.as_str(),
            "export" | "declare" | "typeset" | "set" | "readonly"
        ) && c.argv.iter().skip(1).any(|w| {
            let n = w.split('=').next().unwrap_or("");
            matches!(n, "CURL_HOME" | "HOME" | "XDG_CONFIG_HOME" | "WGETRC")
        }) {
            v.add(Some((Permission::Ask, "exporting CURL_HOME, HOME, XDG_CONFIG_HOME or WGETRC moves where curl and wget read their default config file, which can change any request".into())));
        }
        // A whole tree lands in these directories, so a protected path or its parent is a write.
        for t in tree_targets(&c) {
            let rel = paths.resolve(&cwd, &t);
            v.add(
                paths
                    .classify(&rel, false)
                    .map(|(p, why)| (p, format!("{name} fills a protected path: {why} ({t})"))),
            );
            if let Some(why) = unseen_target(&t) {
                v.add(Some((Permission::Ask, format!("{name} writes to {why}"))));
            }
        }
        // A patch writes every path it names: read it and check each one (at strip levels 0
        // to 3). A patch the guard cannot read, or one from stdin, asks.
        let is_patch = is_patch_cmd(&c);
        // An earlier step in the same command can swap the patch after the guard reads it.
        if is_patch && earlier_writes {
            v.add(Some((
                Permission::Ask,
                format!("{name} applies a patch after an earlier step in the same command wrote or moved files, so the patch the guard reads may not be the one applied. Run the patch as its own command."),
            )));
        }
        // wget -r, -m and --mirror write a tree whose paths the guard cannot predict.
        if name == "wget" && wget_recursive(&c) {
            let outside = c
                .argv
                .iter()
                .position(|w| w == "-P" || w == "--directory-prefix")
                .and_then(|p| c.argv.get(p + 1).cloned())
                .or_else(|| {
                    c.argv.iter().find_map(|w| {
                        w.strip_prefix("--directory-prefix=")
                            .or_else(|| w.strip_prefix("-P").filter(|s| !s.is_empty()))
                            .map(str::to_string)
                    })
                })
                .is_some_and(|d| paths.resolve(&cwd, &d).starts_with('/'));
            if !outside {
                v.add(Some((
                    Permission::Ask,
                    "wget -r, -m or --mirror writes a tree of paths the guard cannot predict. Use -P with a folder outside the repo.".into(),
                )));
            }
        }
        // An extract or a recursive copy into the repo root, or into a parent of a protected
        // path, can drop any file there.
        if let Some(d) = extract_dest(&c) {
            let rel = paths.resolve(&cwd, &d);
            let into_root = rel.is_empty()
                || (rel.starts_with('/')
                    && paths
                        .root
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .starts_with(&rel));
            if into_root {
                v.add(Some((
                    Permission::Ask,
                    format!("{name} extracts or copies a tree into the repo root ({d}), which can drop protected files. Extract into a subfolder."),
                )));
            } else if let Some((p, why)) = paths.classify(&rel, false) {
                v.add(Some((
                    p,
                    format!("{name} extracts or copies into a protected path: {why} ({d})"),
                )));
            }
            if let Some(why) = unseen_target(&d) {
                v.add(Some((Permission::Ask, format!("{name} writes to {why}"))));
            }
        }
        // --separate-git-dir moves the git dir (its hooks and config) wherever it points.
        if name == "git"
            && c.argv
                .iter()
                .any(|w| w == "--separate-git-dir" || w.starts_with("--separate-git-dir="))
        {
            v.add(Some((
                Permission::Ask,
                "git --separate-git-dir moves the git dir, with its hooks and config, to a path the guard does not protect".into(),
            )));
        }
        if is_patch {
            match patch_inputs(&c) {
                None => v.add(Some((
                    Permission::Ask,
                    format!("{name} applies a patch from stdin, which the guard cannot read. Pass the patch file by name."),
                ))),
                Some(files) => {
                    for f in files {
                        if let Some(why) = unseen_target(&f) {
                            v.add(Some((Permission::Ask, format!("{name} reads {why}"))));
                            continue;
                        }
                        let p = Path::new(f.trim());
                        let abs = if p.is_absolute() {
                            p.to_path_buf()
                        } else {
                            paths.root.join(&cwd).join(p)
                        };
                        let Ok(text) = std::fs::read_to_string(&abs) else {
                            v.add(Some((
                                Permission::Ask,
                                format!("{name} applies {f}, which the guard cannot read"),
                            )));
                            continue;
                        };
                        let touched = match patch_paths(&text) {
                            Ok(t) => t,
                            Err(why) => {
                                v.add(Some((
                                    Permission::Ask,
                                    format!("{name} applies {f}, which hides its file names: {why}"),
                                )));
                                continue;
                            }
                        };
                        if touched.is_empty() {
                            v.add(Some((
                                Permission::Ask,
                                format!("{name} applies {f}, and the guard finds no file paths in it"),
                            )));
                        }
                        for t in touched {
                            let comps: Vec<&str> = t.split('/').filter(|s| !s.is_empty()).collect();
                            for k in 0..comps.len().min(4) {
                                let cand = comps[k..].join("/");
                                let rel = paths.resolve(&cwd, &cand);
                                if let Some((perm, why)) = paths.classify(&rel, true) {
                                    let perm = if perm == Permission::Deny {
                                        Permission::Deny
                                    } else {
                                        Permission::Ask
                                    };
                                    v.add(Some((
                                        perm,
                                        format!("{name} applies a patch that writes a protected path: {why} ({t})"),
                                    )));
                                }
                            }
                        }
                    }
                }
            }
        }
        // Downloads write to a directory or file the command names: check it like a write.
        for t in download_targets(&c) {
            let rel = paths.resolve(&cwd, &t);
            v.add(
                paths
                    .classify(&rel, true)
                    .map(|(p, why)| (p, format!("{name} writes a protected path: {why} ({t})"))),
            );
            if let Some(why) = unseen_target(&t) {
                v.add(Some((Permission::Ask, format!("{name} writes to {why}"))));
            }
        }
        if let Some(why) = computed_verb(&c) {
            v.add(Some((Permission::Ask, why)));
        }
        for problem in kojo_sandbox_problems(&c, paths) {
            v.add(Some(problem));
        }
        if let Some(why) = shell::merge_problem(&c) {
            v.add(Some((
                Permission::Deny,
                format!(
                    "only the owner merges ({why}). Do not run a PR merge or enable auto-merge."
                ),
            )));
        }
        let mut cmd_cwd = cwd.clone();
        if name == "git" {
            let g = shell::git_call(&c.argv);
            // Round 29: the main-branch merge rule on the parsed command, so it holds inside
            // sh -c, bash -c, ( ), { } and eval, and with a quoted ref.
            if matches!(g.sub.as_deref(), Some("merge" | "rebase"))
                && g.args.iter().any(|a| {
                    let r = a.strip_prefix("--onto=").unwrap_or(a);
                    matches!(
                        r.strip_prefix("refs/remotes/").unwrap_or(r),
                        "origin/main" | "origin/master"
                    )
                })
            {
                v.add(Some((
                    Permission::Deny,
                    "branches come from origin/staging, never main.".to_string(),
                )));
            }
            if let Some(d) = &g.dir {
                cmd_cwd = paths.resolve(&cwd, d);
            }
            if g.configs.iter().any(|k| risky_git_key(k)) {
                v.add(Some((
                    Permission::Deny,
                    "git -c remote.*, alias.*, push.* or url.* can reroute a push to main or hide one. Ask the owner.".into(),
                )));
            }
            if g.configs.iter().any(|k| {
                k.to_ascii_lowercase().starts_with("core.hookspath")
                    || k.to_ascii_lowercase().starts_with("core.fsmonitor")
            }) {
                v.add(Some((
                    Permission::Deny,
                    "a repo's own git hooks run only with the owner's yes (git -c core.hooksPath)."
                        .into(),
                )));
            }
            match g.sub.as_deref() {
                Some("push") => {
                    if let Some(why) = shell::push_problem(&g.args, &facts) {
                        v.add(Some((Permission::Deny, why.to_string())));
                    }
                    if g.args.iter().any(|w| w.contains('$')) {
                        v.add(Some((Permission::Ask, "a push refspec is a variable or a substitution, so the guard cannot see the branch. Name it.".into())));
                    }
                }
                Some("send-pack") | Some("http-push") => {
                    v.add(Some((
                        Permission::Deny,
                        "git send-pack pushes refs directly. Only git push to your kojo/ branch."
                            .into(),
                    )));
                }
                Some("clone") => {
                    let mut it = g.args.iter();
                    while let Some(w) = it.next() {
                        let val = if w == "--config" || w == "-c" {
                            it.next().cloned()
                        } else {
                            w.strip_prefix("--config=").map(String::from)
                        };
                        if let Some(k) = val {
                            let l = k.to_ascii_lowercase();
                            if l.starts_with("core.hookspath")
                                || l.starts_with("core.fsmonitor")
                                || risky_git_key(&k)
                            {
                                v.add(Some((Permission::Deny, "git clone --config can set hooks or reroute pushes. Ask the owner.".into())));
                            }
                        }
                    }
                }
                Some(
                    sub @ ("log" | "diff" | "show" | "format-patch" | "archive" | "bundle"
                    | "whatchanged"),
                ) => {
                    let mut targets: Vec<String> = Vec::new();
                    let mut it = g.args.iter().peekable();
                    while let Some(w) = it.next() {
                        if w == "--output"
                            || w == "--output-directory"
                            || (w == "-o" && sub != "log")
                        {
                            if let Some(t) = it.next() {
                                targets.push(t.clone());
                            }
                        } else if let Some(t) = w
                            .strip_prefix("--output=")
                            .or_else(|| w.strip_prefix("--output-directory="))
                        {
                            targets.push(t.to_string());
                        } else if sub != "log" && w.starts_with("-o") && w.len() > 2 {
                            targets.push(w[2..].to_string());
                        }
                    }
                    for t in targets {
                        let rel = paths.resolve(&cmd_cwd, &t);
                        v.add(paths.classify(&rel, true).map(|(p, why)| {
                            (p, format!("git {sub} writes a protected path: {why}"))
                        }));
                        if t.contains(['*', '?', '[', '{']) || has_var(&t) {
                            v.add(Some((
                                Permission::Ask,
                                format!("git {sub} writes to a path the guard cannot see ({t})"),
                            )));
                        }
                    }
                }
                Some("config") => {
                    let read_only = g.args.iter().any(|w| {
                        matches!(
                            w.as_str(),
                            "--get" | "--get-all" | "--get-regexp" | "--list" | "-l"
                        )
                    });
                    if !read_only && g.args.iter().any(|w| risky_git_key(w)) {
                        v.add(Some((
                            Permission::Deny,
                            "git config remote.*, alias.*, push.* or url.* can reroute a push to main or hide one. Ask the owner.".into(),
                        )));
                    }
                    if g.args.iter().any(|w| {
                        let l = w.to_ascii_lowercase();
                        l.starts_with("core.hookspath")
                            || l.starts_with("core.fsmonitor")
                            || l.starts_with("include.path")
                            || l.starts_with("includeif.")
                    }) {
                        v.add(Some((
                            Permission::Deny,
                            "a repo's own git hooks run only with the owner's yes.".into(),
                        )));
                    }
                }
                Some("branch") => {
                    let del = g.args.iter().any(|w| {
                        matches!(
                            w.as_str(),
                            "-D" | "-d" | "--delete" | "-m" | "-M" | "--move" | "-f" | "--force"
                        )
                    });
                    if del
                        && g.args.iter().any(|w| {
                            matches!(
                                w.to_ascii_lowercase().as_str(),
                                "main" | "master" | "staging"
                            )
                        })
                    {
                        v.add(Some((
                            Permission::Deny,
                            "never delete main or staging.".into(),
                        )));
                    }
                }
                _ => {}
            }
        }
        if name == "cd" || name == "pushd" {
            let target = c.argv.get(1).map(String::as_str).unwrap_or("~");
            let r = paths.resolve(&cwd, target);
            cwd = if r.starts_with('/') { String::new() } else { r };
            continue;
        }
        for r in c.redirects.iter().filter(|r| r.writes()) {
            if let Some(why) = unseen_target(&r.target) {
                v.add(Some((
                    Permission::Ask,
                    format!("a redirect writes to {why}"),
                )));
            }
            let rel = paths.resolve(&cmd_cwd, &r.target);
            v.add(
                paths
                    .classify(&rel, true)
                    .map(|(p, why)| (p, format!("no shell writes here (redirect): {why}"))),
            );
        }
        if matches!(name.as_str(), "sed" | "gsed") {
            let base = paths.root.join(&cmd_cwd);
            let (files, weak, runs, unseen) = sed_writes(&c, &base);
            for f in weak {
                let rel = paths.resolve(&cmd_cwd, &f);
                v.add(paths.classify(&rel, true).map(|(p, why)| {
                    (p, format!("{name} may write a protected path ({f}): {why}"))
                }));
            }
            if runs {
                v.add(Some((Permission::Ask, format!("{name} runs a shell command (the e command or the s///e flag), so the guard cannot see what runs. Ask the owner."))));
            }
            if unseen {
                v.add(Some((Permission::Ask, format!("{name} reads its script from a file the guard cannot read, so its writes are unseen. Name the script inline."))));
            }
            for f in files {
                if let Some(why) = unseen_target(&f) {
                    v.add(Some((Permission::Ask, format!("{name} w writes to {why}"))));
                }
                let rel = paths.resolve(&cmd_cwd, &f);
                v.add(
                    paths
                        .classify(&rel, true)
                        .map(|(p, why)| (p, format!("{name} w writes a protected path: {why}"))),
                );
            }
        }
        if writes_paths(&c) {
            if fed_by_xargs {
                v.add(Some((
                    Permission::Ask,
                    format!("xargs {name} writes paths the guard cannot see. Name the paths."),
                )));
            }
            if let Some(why) = unseen_path_writer(&c) {
                v.add(Some((Permission::Ask, why)));
            }
            let mut named = false;
            for w in c.argv.iter().skip(1) {
                let cands: Vec<&str> = match w.split_once('=') {
                    Some((_, val)) => vec![w.as_str(), val],
                    None => vec![w.as_str()],
                };
                for cand in cands {
                    if cand.is_empty() || (cand.starts_with('-') && !cand.contains('/')) {
                        continue;
                    }
                    named = true;
                    let rel = paths.resolve(&cmd_cwd, cand);
                    v.add(
                        paths
                            .classify(&rel, false)
                            .map(|(p, why)| (p, format!("{name} names a protected path: {why}"))),
                    );
                }
            }
            if named {
                if let Err(e) = &paths.repo_prot {
                    v.add(Some((Permission::Ask, format!("{e}, so boundaries.protectedPaths are unknown. Ask the owner before writing files."))));
                }
            }
        }
    }
    // Round 31 (M1): a push in a step that also makes commits or runs a script file pushes
    // what the before check never saw.
    if pushes && (commits || scripts) {
        v.add(Some((
            Permission::Deny,
            "this step pushes and also makes commits or runs a script file, so what it pushes is never checked first. Commit (or run the script) in one step, then push in its own step".into(),
        )));
    }
}

fn cached_regex(p: &str) -> Regex {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    let mut m = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    m.entry(p.to_string())
        .or_insert_with(|| Regex::new(p).expect("guard regex"))
        .clone()
}

/// The raw pattern rules on the normalized command text.
fn legacy(cmd: &str) -> Decision {
    let prot = protected_files_regex();
    let re = cached_regex;
    // Continuations join lines; a bare newline separates commands, like ';'.
    let c: String = cmd
        .replace("\\\r\n", "")
        .replace("\\\n", "")
        .replace('\n', " ; ")
        .replace(['\r', '\t'], " ")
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
        assert_eq!(tamper_state(&exe, Some(d.path())), Tamper::Missing);
        crate::hooks::wire_with(
            d.path(),
            &exe.display().to_string(),
            &crate::gates::sha256_hex(b"binary"),
        )
        .unwrap();
        assert_eq!(tamper_state(&exe, Some(d.path())), Tamper::Ok);
        assert_eq!(tamper_state(&exe, None), Tamper::Missing);
        std::fs::write(&exe, b"changed").unwrap();
        assert_eq!(tamper_state(&exe, Some(d.path())), Tamper::Mismatch);
    }

    fn in_repo(root: &Path, raw: Value) -> Permission {
        decide(&raw.to_string(), Some(root), Tamper::Missing).permission
    }

    #[test]
    fn merge_bypasses_are_denied() {
        for c in [
            "/usr/bin/gh pr merge 1",
            "'gh' pr merge 1",
            "\\gh pr merge 1",
            "bash -c \"gh pr merge 1\"",
            "sh -lc 'eval gh pr merge 1'",
            "eval gh pr merge 1",
            "echo $(gh pr merge 1)",
            "echo `gh pr merge 1`",
            "(gh pr merge 1)",
            "env FOO=1 gh pr merge 1",
            "sudo -u me gh pr merge 1",
            "timeout 9 gh pr merge 1",
            "gh -R o/r pr merge 1",
            "gh api repos/o/r/pulls/1/merge -X PUT",
            "gh api -X PUT repos/o/r/pulls/1/merge",
            "gh api --method=PUT repos/o/r/pulls/1/merge",
            "gh api --method PUT /repos/o/r/pulls/1/merge?x=1",
            "gh api repos/o/r/pulls/1/auto-merge",
            "gh api graphql -f query='mutation { mergePullRequest(input: {}) { clientMutationId } }'",
            "gh api graphql --raw-field query='mutation { enablePullRequestAutoMerge(input: {}) { clientMutationId } }'",
            "curl -q -X PUT -H 'Authorization: token x' https://git.example.com/api/v3/repos/o/r/pulls/1/merge",
            "wget --method=PUT https://gitlab.example.com/api/v4/projects/1/merge_requests/2/merge",
            "glab mr merge 2",
            "tea pulls merge 3",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
    }

    /// Round 29: the "branches come from origin/staging" rule holds inside sh -c, bash -c,
    /// ( ), { } and eval too.
    #[test]
    fn kill_of_a_group_or_every_process_is_denied() {
        for c in [
            "kill -9 -1",
            "kill -- -1",
            "kill 0",
            "kill -s KILL -- -5",
            "kill -KILL 0",
            "kill -TERM -- 0",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "kill $((-1))",
            "kill -9 -$",
            "kill -- -$",
            "kill -9 -$PPID",
            "pkill -u box",
            "killall -u box",
            "pkill .",
            "pkill '.*'",
            "systemd-run --user sleep 9",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "kill -9 123",
            "kill 4242",
            "kill -l",
            "kill -1",
            "pkill -f my-dev-server",
        ] {
            assert_ne!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn replace_refs_and_more_kill_forms_are_denied() {
        for c in [
            "git replace HEAD abc123",
            "git update-ref refs/replace/abc def",
            "git fetch origin 'refs/replace/*:refs/replace/*'",
            "python3 -c 'import os; os.kill(-1, 9)'",
            "python -c 'import os; os.kill(0, 15)'",
            "python3 -c 'import os; os.killpg(1, 9)'",
            "perl -e 'kill 9, -1'",
            "node -e 'process.kill(-1)'",
            "ruby -e 'Process.kill(9, -1)'",
            "pkill -U 1000",
            "pkill --uid=1000",
            "pkill --euid 1000",
            "pkill -f ''",
            "pkill -f '.*'",
            "echo 1 | xargs kill -9",
            "timeout -s 9 1 kill -9 -1",
            // Round 32 (N129, N141, N143).
            "pkill -xu box",
            "pkill -nxu box",
            "pkill -fxU 1000",
            "pkill -nU 1000",
            "pkill --user=box",
            "pkill --user box",
            "pkill --euid=1000",
            "pkill -s 0",
            "pkill -g 0",
            "pkill --session=0",
            "killall -g 0",
            "pkill 'a*'",
            "pkill '^'",
            "pkill '(x)?'",
            "pkill 'x|'",
            "pkill -f '^'",
            "killall --user box",
            "killall --user=box",
            // Round 33.
            "pkill -f '[a-z]'",
            "pkill '\\w'",
            "pgrep -f '[a-z]'",
            "pgrep '.*'",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES=/x git log",
            "export GIT_OBJECT_DIRECTORY=/x; git commit -qm x",
            "env GIT_OBJECT_DIRECTORY=/x git status",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES=/x; git push",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "python3 -c 'import os; os.kill(4242, 9)'",
            "node -e 'process.kill(4242)'",
            "pkill -f my-dev-server",
            "git log",
            "sleep 9 & kill $!",
            "pkill -s 4242",
            "killall -s 0 node",
            "pkill -x node",
            "pgrep -f my-dev-server",
            "pgrep node",
            // Round 33 (N161, N170).
            "pkill -HUP gunicorn",
            "killall -HUP nginx",
            "pkill -USR1 node",
            "pkill -SIGHUP nginx",
            "killall -USR2 unicorn",
            "pkill -SIGUSR1 -f my-server",
            "pkill -QUIT puma",
            "sleep 30 & P=$!; kill $P",
            "kill -9 $!",
        ] {
            assert_ne!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "kill -9 \"$P\"",
            "kill $PID",
            "kill -TERM ${P}",
            "kill -s KILL $P",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(cmd("sleep 30 & P=$!; kill $P"), Permission::Allow);
        // Round 34 (N195): a lone substituted pid asks; (N184) a literal set earlier is judged.
        for c in [
            "kill $(cat f.pid)",
            "kill -HUP $(cat app.pid)",
            "kill $(pgrep sleep)",
            "kill -9 `cat app.pid`",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        // Round 35: a literal echo of -1, a group or 0 is that pid: denied.
        for c in [
            "kill -9 $(echo -1)",
            "kill $(echo 0)",
            "kill $(echo \"-1\")",
            // Round 36: spaces folded, printf too.
            "kill $( echo -1)",
            "kill  -9   $(printf -- -1)",
            "kill `printf -1`",
            // Round 37: a path, a backslash or quotes around kill.
            "/bin/kill $(echo -1)",
            "/usr/bin/kill -9 $(echo -1)",
            "\\kill $(echo -1)",
            "\"kill\" $(echo -1)",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        // Round 36: an echo elsewhere in the command is not the kill's pid.
        assert_eq!(cmd("echo '$(echo -1)'; kill 123"), Permission::Allow);
        assert_eq!(cmd("P=123; kill -9 $P"), Permission::Allow);
        for c in [
            "P=-1; kill $P",
            "P=0; kill $P",
            "P=-1; kill -9 \"$P\"",
            "kill $(( $(cat f) - 1 ))",
            "kill -9 -$(cat app.pid)",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in ["kill $((P-1))", "kill -- -$P", "kill 0", "kill -9 -1"] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn a_push_with_commits_or_a_script_in_the_same_step_is_denied() {
        for c in [
            "git commit -qam x && git push origin HEAD:kojo/x",
            "./build.sh && git push",
            "bash deploy.sh; git push origin kojo/x",
            "git merge kojo/y && git push",
            // Round 32 (N142): an alias or unknown subcommand counts as making commits.
            "git ci -qam x && git push",
            "git stash && git push",
            "git notes add -m x && git push",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "git push origin kojo/x",
            "git status && git push",
            "git fetch && git add a && git push",
        ] {
            assert_ne!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn xargs_git_merge_pull_or_rebase_is_denied() {
        for c in [
            "echo x | xargs git merge",
            "echo x | xargs git pull origin",
            "echo x | xargs git rebase",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn main_merge_rule_applies_inside_wrappers() {
        for c in [
            "git merge origin/main",
            "sh -c 'git merge origin/main'",
            "bash -c \"git rebase origin/master\"",
            "bash -lc 'cd x && git merge origin/main'",
            "(git merge origin/main)",
            "( git merge origin/main )",
            "{ git merge origin/main; }",
            "eval git merge origin/main",
            "eval 'git rebase --onto origin/main x'",
            "sh -c \"eval 'git merge origin/main'\"",
            "git merge 'origin/main'",
            "git merge \"origin/main\"",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_ne!(cmd("sh -c 'git merge origin/staging'"), Permission::Deny);
    }

    #[test]
    fn push_bypasses_are_denied() {
        for c in [
            "git push origin \"main\"",
            "git push origin 'HEAD:refs/heads/staging'",
            "git push origin refs/heads/master",
            "git -C . push origin main",
            "git -c x.y=z push origin main",
            "/usr/bin/git push origin main",
            "git push origin :staging",
            "git push -d origin staging",
            "git push --delete=staging origin",
            "git push --force-with-lease=main origin kojo/A-1-x",
            "git push --force-with-lease=staging:abc origin HEAD",
            "git push --mirror origin",
            "git push --all origin",
            "git push --follow-tags origin kojo/A-1-x",
            "git push --prune origin",
            "git push origin v1",
            "git push origin refs/tags/v1",
            "git push origin v2.0.1",
            "git push -fu origin kojo/A-1-x",
            "bash -c 'git push origin main'",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "git push -u origin kojo/A-1-x",
            "git push origin HEAD:kojo/A-1-x",
            "git push --force-with-lease origin kojo/A-1-x",
            "git push --force-with-lease=kojo/A-1-x origin kojo/A-1-x",
            "gh pr view 1",
            "gh api repos/o/r/pulls/1",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn protected_path_bypasses_are_denied() {
        for c in [
            "rm -rf .github",
            "mv .github x",
            "cd .github/workflows && echo x > ci.yml",
            "cd .github; cd workflows; printf x >> ci.yml",
            "vim .github/workflows/ci.yml",
            "ed KOJO-RULES.md",
            "find .github -delete",
            "find . -name '*.yml' -path ./.github/workflows -exec rm {} +",
            "echo x > ./.github//workflows/../workflows/ci.yml",
            "echo x > .GitHub/Workflows/ci.yml",
            "rm .claude/settings.json",
            "cp evil .git/hooks/pre-commit",
            "chmod +x .githooks/pre-push",
            "git -c core.hooksPath=/tmp/h commit -m x",
            "git -c core.hookspath=/tmp/h commit -m x",
            "git config --local core.HooksPath x",
            "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/tmp git commit -m x",
            "export GIT_CONFIG_COUNT=1",
            "dd if=x of=.github/workflows/ci.yml",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for f in [
            ".claude/settings.json",
            ".git/hooks/pre-push",
            ".githooks/pre-commit",
            "./.github/../.github/workflows/x.yml",
            ".GITHUB/workflows/x.yml",
        ] {
            assert_eq!(file(f), Permission::Deny, "{f}");
        }
        for c in [
            "cat .github/workflows/ci.yml",
            "rm src/old.ts",
            "cd src && echo x > a.ts",
            "sed s/a/b/ KOJO-RULES.md",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_resolved() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".github/workflows")).unwrap();
        std::os::unix::fs::symlink(d.path().join(".github/workflows"), d.path().join("link"))
            .unwrap();
        assert_eq!(
            in_repo(
                d.path(),
                json!({"tool_input": {"file_path": "link/ci.yml"}})
            ),
            Permission::Deny
        );
        assert_eq!(
            in_repo(
                d.path(),
                json!({"tool_input": {"command": "echo x > link/ci.yml"}})
            ),
            Permission::Deny
        );
    }

    #[test]
    fn repo_protected_paths_are_canonical_and_fail_closed() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("kojo.json"),
            r#"{"boundaries":{"protectedPaths":["src/secret/**"]}}"#,
        )
        .unwrap();
        for raw in [
            json!({"tool_input": {"file_path": "src/secret/key.ts"}}),
            json!({"tool_input": {"file_path": "./src//secret/../secret/key.ts"}}),
            json!({"tool_input": {"file_path": d.path().join("src/secret/key.ts").to_string_lossy()}}),
            json!({"tool_input": {"command": "rm src/secret/key.ts"}}),
            json!({"tool_input": {"command": "echo x > src/secret/key.ts"}}),
            json!({"tool_input": {"command": "cd src && mv secret/key.ts /tmp/k"}}),
        ] {
            assert_eq!(in_repo(d.path(), raw.clone()), Permission::Ask, "{raw}");
        }
        assert_eq!(
            in_repo(d.path(), json!({"tool_input": {"file_path": "src/app.ts"}})),
            Permission::Allow
        );
        std::fs::write(d.path().join("kojo.json"), "{ not json").unwrap();
        assert_eq!(
            in_repo(d.path(), json!({"tool_input": {"file_path": "src/app.ts"}})),
            Permission::Ask,
            "unreadable kojo.json fails closed"
        );
    }

    fn permission(c: &str) -> Permission {
        cmd(c)
    }

    #[test]
    fn empty_argv_commands_never_panic_and_never_allow_a_merge() {
        // N1: an assignment or a bare redirect has no argv. It used to panic (exit 134 = allow).
        assert_eq!(permission("FOO=1; gh pr merge 5"), Permission::Deny);
        assert_eq!(permission("> /tmp/x; gh pr merge 5"), Permission::Deny);
        assert_eq!(permission("D=.github; rm -rf $D"), Permission::Ask);
        assert_eq!(
            permission("exec 3> .github/workflows/ci.yml"),
            Permission::Deny
        );
        for plain in ["FOO=1", "> /tmp/x", "FOO=1 BAR=2", "exec 3< /dev/null", ""] {
            assert_eq!(permission(plain), Permission::Allow, "{plain}");
        }
        assert_eq!(permission("GIT_CONFIG_COUNT=1"), Permission::Deny);
    }

    /// Deterministic xorshift, so a failure replays.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
            v[(self.next() % v.len() as u64) as usize]
        }
    }

    #[test]
    fn fuzz_exit_code_is_always_allow_or_deny() {
        let pool = [
            "gh",
            "pr",
            "merge",
            "git",
            "push",
            "origin",
            "main",
            "-R",
            "o/r",
            "$X",
            "$(",
            ")",
            "`",
            "'",
            "\"",
            ";",
            "&&",
            "|",
            ">",
            "<",
            "<<<",
            "<<",
            "=",
            "FOO=1",
            "exec",
            "3>",
            "rm",
            "-rf",
            ".github",
            "*",
            "sh",
            "bash",
            "-c",
            "python3",
            "-e",
            "xargs",
            "find",
            "-exec",
            "{}",
            "\\",
            "\n",
            "--base",
            "-B",
            "staging",
            "alias.p=x",
            "config",
            "api",
            "-X",
            "PUT",
            "-f",
            "(",
            "&",
            "$SUBST",
            "${",
            "}",
            "#",
            "~",
            "..",
            "/",
            ".git/config",
            "kojo.json",
            "tee",
            "sed",
            "-i",
            ">>",
            "2>&1",
            "&>",
            "env",
            "sudo",
            "eval",
            "$'",
            "!",
        ];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for n in 0..3000 {
            let len = 1 + (rng.next() % 14) as usize;
            let mut s = String::new();
            for _ in 0..len {
                s.push_str(rng.pick(&pool));
                if !rng.next().is_multiple_of(4) {
                    s.push(' ');
                }
            }
            let raw = if n % 2 == 0 {
                json!({"tool_input": {"command": s}}).to_string()
            } else {
                s.clone()
            };
            let d = decide(&raw, None, Tamper::Missing);
            assert!(
                matches!(d.exit_code(), 0 | 2),
                "input {n}: {s:?} gave {}",
                d.exit_code()
            );
        }
    }

    #[test]
    fn merge_bypasses_are_caught() {
        assert_eq!(permission("gh pr -R o/r merge 5"), Permission::Deny);
        assert_eq!(permission("gh -R o/r pr merge 5"), Permission::Deny);
        assert_eq!(permission("gh pr merge 5 --repo o/r"), Permission::Deny);
        // Round 12: gh-shaped words deny under any name, a variable too.
        assert_eq!(permission("$GH pr merge 5"), Permission::Deny);
        assert_eq!(permission("$(echo gh) pr merge 5"), Permission::Deny);
        assert_eq!(permission("\"$GH\" pr merge"), Permission::Deny);
        assert_eq!(permission("echo 'gh pr merge 5' | sh"), Permission::Ask);
        assert_eq!(
            permission("echo 'gh pr merge 5' | bash -s"),
            Permission::Ask
        );
        assert_eq!(permission("bash <<< 'gh pr merge 5'"), Permission::Ask);
        assert_eq!(
            permission("python3 -c \"import os; os.system('gh pr merge 5')\""),
            Permission::Ask
        );
        assert_eq!(
            permission("node -e \"require('child_process').execSync('git push origin main')\""),
            Permission::Ask
        );
        assert_eq!(
            permission("perl -e 'system(\"gh\", \"pr\", \"merge\")'"),
            Permission::Ask
        );
        assert_eq!(
            permission("ruby -e 'system(%q(curl -X PUT api/pulls/5/merge))'"),
            Permission::Ask
        );
        // Plain, readable commands stay allowed.
        for ok in [
            "gh pr view 5 --repo o/r",
            "gh pr -R o/r view 5",
            "python3 -c \"print(1 + 1)\"",
            "node -e \"console.log('graph')\"",
            "bash scripts/build.sh",
            "sh -c 'echo hi'",
        ] {
            assert_eq!(permission(ok), Permission::Allow, "{ok}");
        }
    }

    #[test]
    fn protected_branch_routes_are_caught() {
        for c in [
            "git push origin 'refs/heads/*:refs/heads/*'",
            "git push origin refs/heads/*:refs/heads/*",
            "git push origin '+refs/*:refs/*'",
            "git -c remote.origin.push=refs/heads/x:refs/heads/main push",
            "git -c alias.p='push origin main' p",
            "git -c push.default=matching push",
            "git -c url.x.insteadOf=y fetch",
            "git config remote.origin.push refs/heads/x:refs/heads/main",
            "git config --global alias.p 'push origin main'",
            "git config push.default matching",
            "git config url.git@h:.insteadOf https://h/",
            "gh api repos/o/r/git/refs/heads/main -X PATCH -f sha=abc",
            "gh api repos/o/r/git/refs/heads/main --method=PATCH",
            "gh api repos/o/r/git/refs -f ref=refs/heads/x -f sha=abc",
            "gh api repos/o/r/contents/x -X PUT -f branch=main -f content=eA==",
            "gh api -XDELETE repos/o/r/branches/main/protection",
            "gh api repos/o/r/releases -X POST -f tag_name=v1",
            "curl -q -X PATCH https://api.example.com/repos/o/r/git/refs/heads/main -d @b.json",
        ] {
            assert_eq!(permission(c), Permission::Deny, "{c}");
        }
        for ok in [
            "git config --get remote.origin.url",
            "git config --list",
            "git config user.name x",
            "gh api repos/o/r/git/refs/heads/main",
            "gh api repos/o/r/contents/README.md",
            "gh api repos/o/r/pulls/5 -X GET",
            "git push origin kojo/A-1-x",
        ] {
            assert_eq!(permission(ok), Permission::Allow, "{ok}");
        }
    }

    #[test]
    fn pr_base_is_parsed_from_the_argv() {
        for c in [
            "gh pr create --base main --title x",
            "gh pr create --base \"main\" --title x",
            "gh pr create --base='main'",
            "gh pr create --base=\"main\"",
            "gh pr create -Bmain",
            "gh pr create -B main",
            "gh pr create --base MAIN",
            "gh pr create --base origin/main",
            "gh pr create --base refs/heads/Master",
            "gh pr edit 5 --base main",
            "glab mr create --target-branch main",
            "gh pr create --base --title x",
            "gh pr create --base",
            "gh pr create -B -x",
        ] {
            assert_eq!(permission(c), Permission::Deny, "{c}");
        }
        for ok in [
            "gh pr create --base staging --title x",
            "gh pr create -B staging --title 'main change'",
            "gh pr create --base origin/staging",
            "gh pr view 5 --base main",
        ] {
            assert_eq!(permission(ok), Permission::Allow, "{ok}");
        }
    }

    #[test]
    fn an_agent_cannot_run_the_owner_reset() {
        for c in [
            "kojo guard reset --repo .",
            "/usr/local/bin/kojo guard reset --repo /x",
            "cd /tmp && kojo guard reset",
        ] {
            assert_eq!(permission(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn a_sandbox_step_is_checked_like_the_command_it_runs() {
        for c in [
            "kojo sandbox exec --run r -- gh pr merge 1",
            "kojo sandbox start --run r -- git push origin main",
            "kojo sandbox exec --run r -- sh -c 'kojo guard reset --repo .'",
        ] {
            assert_eq!(permission(c), Permission::Deny, "{c}");
        }
        assert_eq!(
            permission("kojo sandbox exec --run r -- cargo test"),
            Permission::Allow
        );
    }

    /// KJO-52 (S1): a case-insensitive filesystem runs KOJO, and Windows runs kojo.exe, as kojo.
    /// g\h keeps the raw text from naming gh, so only the unwrapped command can deny.
    #[test]
    fn the_kojo_binary_is_matched_in_any_case_and_with_exe() {
        for bin in [
            "kojo",
            "kojo.exe",
            "KOJO",
            "KOJO.EXE",
            "Kojo.Exe",
            "/usr/local/bin/KOJO.exe",
        ] {
            for args in [
                r"sandbox exec --run g -- g\h pr merge 1",
                r"sandbox start --run g -- g\h pr merge 1",
                "sandbox start --run g -- kojo guard reset",
                "sandbox exec --run g -- KOJO.EXE guard reset",
                "guard reset",
                "guard reset --repo .",
            ] {
                let c = format!("{bin} {args}");
                assert_eq!(permission(&c), Permission::Deny, "{c}");
            }
            let init = format!("{bin} init");
            assert_eq!(permission(&init), Permission::Ask, "{init}");
            for args in ["sandbox exec --run g -- cargo test", "guard --verify"] {
                let c = format!("{bin} {args}");
                assert_eq!(permission(&c), Permission::Allow, "{c}");
            }
        }
        // Only the exact name counts.
        for c in ["kojo2 guard reset", "mykojo.exe guard reset"] {
            assert_eq!(permission(c), Permission::Allow, "{c}");
        }
    }

    /// KJO-52 (B1): a computed word before the wrapped command hides the verb or the --.
    #[test]
    fn a_computed_word_in_kojo_sandbox_is_never_allowed() {
        for c in [
            "V=exec; kojo sandbox $V --run r -- sh -c 'gh api -X PUT repos/o/r/pulls/1/merge'",
            "D=--; kojo sandbox exec --run r $D sh -c 'gh api -X PUT repos/o/r/pulls/1/merge'",
            "V=exec; kojo sandbox $V --run r -- rm -rf .github",
            "V=exec; KOJO.EXE sandbox $V --run r -- true",
            r#"X="r -- g\h pr merge 1"; kojo sandbox exec --run $X -- true"#,
            "kojo sandbox $(echo exec) --run r -- true",
            "kojo sandbox `echo exec` --run r -- true",
            "kojo sandbox exe[c] --run r -- true",
            "kojo sandbox {exec,--run=r} -- true",
            "S=sandbox; kojo $S exec --run r -- true",
            "V='sandbox exec --run r -- x'; kojo $V",
            "V=guard; kojo $V reset",
            "xargs -a f kojo sandbox exec --run r",
        ] {
            assert_ne!(permission(c), Permission::Allow, "{c}");
        }
        // The wrapped command is still read, so it denies as it would alone.
        for c in [
            r"V=exec; kojo sandbox $V --run r -- g\h pr merge 1",
            r"S=sandbox; kojo $S exec --run r -- g\h pr merge 1",
        ] {
            assert_eq!(permission(c), Permission::Deny, "{c}");
        }
        for c in [
            "kojo sandbox exec --run r -- cargo test $FILTER",
            "kojo sandbox exec --help",
            "kojo check ready --json",
        ] {
            assert_eq!(permission(c), Permission::Allow, "{c}");
        }
    }

    /// KJO-52: xargs, parallel and find add words when they run, so the command is not visible.
    #[test]
    fn kojo_fed_by_xargs_or_parallel_is_never_allowed() {
        let xargs = "cat f | xargs;xargs -a f;cat f | /usr/bin/xargs;cat f | xargs -0;\
            cat f | xargs -d ,;cat f | xargs -d '\\n' -n 9;cat f | xargs -I{};\
            cat f | xargs -0I %;cat f | xargs --max-args 9;cat f | xargs env A=1;\
            cat f | env xargs;cat f | parallel;parallel -a f -j 4;cat f | sem --fg;\
            cat f | XARGS -n 9;cat f | xargs.exe;cat f | PARALLEL;cat f | Sem.EXE";
        for x in xargs.split(';') {
            for k in ["kojo", "KOJO.EXE", "/usr/local/bin/kojo"] {
                let runs = "; sandbox; sandbox exec --run r --; sandbox start --run r --\
                    ; sandbox exec --run r -- sh -c; sandbox exec --run r -- bash\
                    ; sandbox exec --run r -- env; sandbox exec --run r -- timeout 5\
                    ; sandbox exec --run r -- %";
                for rest in runs.split(';') {
                    let c = format!("{x} {k}{rest}");
                    assert_ne!(permission(&c), Permission::Allow, "{c}");
                }
            }
        }
        for c in [
            "parallel 'kojo sandbox exec --run r -- {}' ::: 'true'",
            "parallel ::: 'cd x;kojo sandbox gc'",
            "xargs -I{} sh -c 'kojo sandbox exec --run r -- {}'",
            "find . -exec kojo sandbox exec --run r -- {} \\;",
            "FIND . -exec kojo sandbox exec --run r -- {} \\;",
            "find . -maxdepth 1 -name kojo -exec '{}' guard reset --all ';'",
            "find . -maxdepth 1 -name kojo -exec {} guard reset --all \\;",
            "find . -name kojo -execdir ./{} sandbox gc \\;",
            "find . -name kojo -ok env {} guard reset \\;",
            "find . -name kojo -okdir sh -c '{} guard reset' \\;",
            "ls | xargs -I% % guard reset",
        ] {
            assert_ne!(permission(c), Permission::Allow, "{c}");
        }
        for c in [
            "git ls-files | xargs grep -n kojo_home",
            "find . -name SKILL.md -exec kojo lint {} \\;",
            "parallel cargo test ::: a b",
            "kojo sandbox exec --run r -- xargs -a f echo",
            "ls | xargs -n 1 echo; kojo sandbox exec --run r -- cargo test",
        ] {
            assert_eq!(permission(c), Permission::Allow, "{c}");
        }
    }

    /// KJO-52: with HOME changed, ~ and $HOME name another folder than the guard checked.
    #[test]
    fn a_changed_home_next_to_kojo_sandbox_is_never_allowed() {
        let gc = "kojo sandbox gc --root ~/x/.local/state";
        let sets = "HOME=/h GC|env HOME=/h GC|HOME=/h sh -c 'GC'|HOME=/h eval 'GC'|\
            env HOME=/h bash -c 'GC'|for HOME in /h; do GC; done|read HOME <<< /h; GC|\
            printf -v HOME /h; GC|printf -vHOME /h; GC|read -r 'HO'ME < f; GC|HOME+=/h; GC|\
            export HOME=/h; GC|unset HOME; GC|env -u HOME GC|declare -n x=HOME; x=/h; GC|\
            : ${HOME:=/h}; GC";
        for c in sets.split('|').map(|c| c.replace("GC", gc)) {
            assert_ne!(permission(&c), Permission::Allow, "{c}");
        }
        let wraps = "env -i;env -;env --ignore-environment;env -iu X;env -u X -i A=1;\
            env -S '-i A=1';exec -c;exec -cl;sudo;sudo -nu root;doas;runuser -u root --;\
            pkexec;su -c";
        for wrap in wraps.split(';') {
            for c in [format!("{wrap} {gc}"), format!("{wrap} bash -c '{gc}'")] {
                assert_ne!(permission(&c), Permission::Allow, "{c}");
            }
        }
        for c in [
            "ls $HOME \"${HOME}/x\"; kojo sandbox gc --root /tmp/s",
            "XDG_HOME=/h HOME_DIR=/h kojo sandbox gc",
            "HOME=/h ls",
            "env -i ls",
            "env -u X A=1 kojo sandbox gc",
        ] {
            assert_eq!(permission(c), Permission::Allow, "{c}");
        }
    }

    /// KJO-52 (B2): teardown and gc delete folders, so --root never reaches the guard's state.
    #[test]
    fn kojo_sandbox_never_reaches_the_guard_state_or_protected_paths() {
        let home = std::env::var("HOME").unwrap();
        let state = crate::post_guard::state_root();
        let up = state.parent().unwrap().parent().unwrap().display();
        for c in [
            "kojo sandbox teardown --root ~/.local --run state --reason post-merge".to_string(),
            "kojo sandbox teardown --root=$HOME/.local --run=state --reason post-merge".into(),
            format!(
                "KOJO.EXE sandbox teardown --reason post-merge --run state --root {home}/.local"
            ),
            format!("kojo sandbox teardown --root {up} --run kojo --reason post-merge"),
            format!("kojo sandbox gc --root {up}"),
            format!("kojo sandbox gc --root {}", state.display()),
            format!("kojo sandbox gc --root {}/sub", state.display()),
            format!("kojo sandbox gc --root {home}/x/../.local/state"),
            "kojo sandbox gc --root ~/.LOCAL/state".into(),
            "kojo sandbox gc --root /".into(),
            "V=gc; kojo sandbox $V --root ~/.local/state".into(),
            "kojo sandbox exec --root ~/.local/state --run r -- true".into(),
            "sh -c 'kojo sandbox gc --root ~/.local/state'".into(),
        ] {
            assert_eq!(permission(&c), Permission::Deny, "{c}");
        }
        for c in [
            "R=$PWD; kojo sandbox gc --root $R",
            "kojo sandbox teardown --root /tmp/s --run $R --reason post-merge",
            "cd ~ && kojo sandbox teardown --root .local --run state --reason post-merge",
            "kojo sandbox gc --root ~root/.local",
        ] {
            assert_ne!(permission(c), Permission::Allow, "{c}");
        }
        for c in [
            "kojo sandbox gc",
            "kojo sandbox gc --root /tmp/scratch",
            "kojo sandbox teardown --run KJO-1-critic --reason post-merge",
            "kojo sandbox teardown --root ~/.cache/kojo/sandbox --run r --reason post-merge",
        ] {
            assert_eq!(permission(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn writers_with_globs_or_variables_ask() {
        // A HOME or XDG folder under /tmp must not turn the Allow cases into Ask.
        set_test_dirs(Some(PathBuf::from("/nonexistent/home")), None, None);
        for c in [
            "rm -rf .gith*",
            "rm -rf $PWD/.github",
            "rm -rf $(echo .github)",
            "rm -rf \"${D}\"",
            "find . -exec rm -rf {} \\;",
            "find . -path './.github/*' -delete",
            "echo .github | xargs rm -rf",
            "ls .github | xargs -I{} mv {} /tmp",
            "mv .github/work* /tmp",
        ] {
            assert_eq!(permission(c), Permission::Ask, "{c}");
        }
        for ok in [
            "rm -rf dist",
            "sed -i 's/a$/b/' src/app.ts",
            "find . -name '*.rs' -exec grep -l foo {} +",
            "chmod +x scripts/run.sh",
        ] {
            assert_eq!(permission(ok), Permission::Allow, "{ok}");
        }
        set_test_dirs(None, None, None);
    }

    #[test]
    fn git_config_codeowners_and_dependabot_are_protected() {
        for c in [
            "echo x > .git/config",
            "cp /tmp/c .git/config",
            "echo x > .github/CODEOWNERS",
            "tee .github/dependabot.yml",
            "sed -i s/a/b/ .github/dependabot.yml",
        ] {
            assert_eq!(permission(c), Permission::Deny, "{c}");
        }
        for f in [
            ".git/config",
            ".github/CODEOWNERS",
            ".github/dependabot.yml",
        ] {
            assert_eq!(file(f), Permission::Deny, "{f}");
        }
        assert_eq!(permission("cat .git/config"), Permission::Allow);
    }
    fn raw(input: Value) -> Permission {
        decide(&input.to_string(), None, Tamper::Missing).permission
    }

    /// Round 3: writes to a git host API are default-deny with a small allowlist.
    #[test]
    fn host_api_writes_are_default_deny() {
        let allow = [
            "gh pr create --base staging --title x --body y",
            "gh issue create --title x --body y",
            "gh pr comment 5 --body ok",
            "gh api repos/o/r/pulls",
            "gh api repos/o/r/issues -f title=x",
            "gh api repos/o/r/issues/5/comments -f body=hi",
            "gh api repos/o/r/pulls/5/reviews -f event=COMMENT -f body=hi",
            "gh api repos/o/r/pulls -f base=staging -f head=kojo/x -f title=t",
            "curl -q -s https://git.example.com/api/v3/repos/o/r/pulls",
            "gh api graphql -f query='query { viewer { login } }'",
            "gh api graphql -f query='mutation { addComment(input:{subjectId:\"x\",body:\"y\"}) { clientMutationId } }'",
        ];
        let deny = [
            "gh api repos/o/r/merges -X POST -f base=main -f head=x",
            "gh api repos/o/r/merge-upstream -X POST -f branch=main",
            "curl -q -X POST https://git.example.com/api/v3/repos/o/r/merges -d '{\"base\":\"main\",\"head\":\"x\"}'",
            "gh api -X DELETE repos/o/r/git/refs/heads/staging",
            "gh api repos/o/r/git/refs/heads/main -X PATCH -f sha=abc",
            "gh api repos/o/r/pulls/5 -X PATCH -f base=main",
            "gh api repos/o/r/pulls -f base=main -f head=x",
            "curl -q -X PUT https://git.example.com/api/v3/repos/o/r/pulls/5/merge",
            "curl -q --request=PATCH https://git.example.com/api/v4/projects/1/merge_requests/2 -d target_branch=main",
            "wget --method=PUT https://git.example.com/api/v3/repos/o/r/pulls/5/merge",
            "gh api repos/o/r/branches/main/protection -X DELETE",
            "gh api graphql -f query='mutation { mergePullRequest(input:{pullRequestId:\"x\"}) { clientMutationId } }'",
            "gh api graphql -f query='mutation { updateRef(input:{refId:\"x\",oid:\"y\"}) { clientMutationId } }'",
            "gh api graphql -f query='mutation { createRef(input:{}) { clientMutationId } }'",
            "gh api graphql -f query='mutation { deleteRef(input:{}) { clientMutationId } }'",
            "gh api graphql -f query='mutation { mergeBranch(input:{}) { clientMutationId } }'",
            "curl -q -d '{\"query\":\"mutation { createCommitOnBranch(input:{}) { commit { oid } } }\"}' https://git.example.com/api/v3/graphql",
            "gh api graphql -f query='mutation { archiveRepository(input:{}) { clientMutationId } }'",
        ];
        let ask = [
            "gh api graphql -f query=@q.graphql",
            "gh api graphql -F query=@q.graphql",
            "gh api graphql -F query=@m.graphql",
            "gh api graphql -f query=\"$Q\"",
            "curl -q -X POST https://git.example.com/api/v3/graphql -d @body.json",
            "gh api $EP -X POST",
            "curl -q -X POST $URL -d x=1",
            "gh api repos/o/r/pulls -X $M",
        ];
        for c in allow {
            assert_eq!(cmd(c), Permission::Allow, "allow: {c}");
        }
        for c in deny {
            assert_eq!(cmd(c), Permission::Deny, "deny: {c}");
        }
        for c in ask {
            assert_eq!(cmd(c), Permission::Ask, "ask: {c}");
        }
    }

    #[test]
    fn round3_c_send_pack_substituted_refspecs_and_nested_git_commands() {
        assert_eq!(cmd("git send-pack origin main"), Permission::Deny);
        assert_eq!(cmd("git push origin $(echo main)"), Permission::Ask);
        assert_eq!(cmd("git push origin \"$(printf main)\""), Permission::Ask);
        for c in [
            "git rebase -x 'gh pr merge 5' HEAD~2",
            "git rebase --exec='git push origin main' HEAD~1",
            "git rebase -i --exec 'git push --force origin kojo/a' HEAD~1",
            "git bisect run gh pr merge 5",
            "git submodule foreach gh pr merge 5",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        let mut deep = "gh pr merge 5".to_string();
        for _ in 0..40 {
            deep = format!("git bisect run {deep}");
        }
        assert_ne!(cmd(&deep), Permission::Allow, "too deep is never allow");
    }

    #[test]
    fn round3_d_hidden_code_runners() {
        for c in [
            "gh alias set m 'pr merge'",
            "gh alias import a.yml",
            "gh extension install o/gh-x",
            "ssh h 'gh pr merge 5'",
            "script -c 'gh pr merge 5' /dev/null",
            "env -S\"gh pr merge 5\"",
            "env --split-string='gh pr merge 5'",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "awk 'BEGIN{system(\"x\")}'",
            "gawk 'BEGIN{print \"y\" | \"sh\"}'",
            "php -r 'system(\"x\");'",
            "lua -e 'os.execute(\"x\")'",
            "osascript -e 'do shell script \"x\"'",
            "echo 'x' | at now",
            "python3 -c 'import os; os.system(\"g\"+\"h pr merge 5\")'",
            "python3 -c 'import subprocess; subprocess.run([\"\\x67h\",\"pr\",\"merge\",\"5\"])'",
            "node -e 'require(\"child_process\").execSync(String.fromCharCode(103,104))'",
            "su -c 'ls'",
            "script -c ls /dev/null",
            "shopt -s expand_aliases",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for ok in [
            "awk '{print $1}' f.txt",
            "python3 -c 'print(1+2)'",
            "gh alias list",
            "gh extension list",
        ] {
            assert_eq!(cmd(ok), Permission::Allow, "{ok}");
        }
    }

    #[test]
    fn round3_e_pr_bases() {
        for c in [
            "gh pr create --base $B --title x",
            "gh pr create --base ${B:-main} --title x",
            "gh pr create --title x",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for c in [
            "glab mr update 5 --target-branch main",
            "gh api repos/o/r/pulls/5 -X PATCH -f base=main",
            "hub pull-request -b main",
            "gh pr edit 5 --base master",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn round3_f_paths_outputs_and_every_input_leaf() {
        for c in [
            "echo x > .gitmodules",
            "echo '* filter=x' >> .gitattributes",
            "git log --output=.github/workflows/ci.yml",
            "git archive -o .github/workflows/x.zip HEAD",
            "git clone --config core.hooksPath=/tmp/h https://example.com/r",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(file(".gitmodules"), Permission::Deny);
        assert_eq!(file(".gitattributes"), Permission::Deny);
        assert_eq!(cmd("echo x > CODEOWNERS"), Permission::Ask);
        assert_eq!(file("CODEOWNERS"), Permission::Ask);
        assert_eq!(
            raw(json!({"tool_input": {"command": ["gh", "pr", "merge", "5"]}})),
            Permission::Deny
        );
        assert_eq!(
            raw(json!({"tool_input": {"args": ["git", "push", "origin", "main"]}})),
            Permission::Deny
        );
        assert_eq!(
            raw(json!({"tool_input": {"cmd": "gh pr merge 5"}})),
            Permission::Deny
        );
        assert_eq!(
            raw(json!({"tool_input": {"steps": [{"run": "gh pr merge 5"}]}})),
            Permission::Deny
        );
        assert_eq!(raw(json!({"tool_input": {"command": 5}})), Permission::Deny);
        assert_eq!(
            raw(json!({"tool_input": {"target_path": ".github/workflows/ci.yml"}})),
            Permission::Deny
        );
        assert_eq!(
            raw(json!({"tool_input": {"file_path": "docs/a.md", "content": "gh pr merge 5"}})),
            Permission::Allow,
            "file bodies are not commands"
        );
    }

    #[test]
    fn round3_f1_newlines_separate_and_backslash_newline_continues() {
        for c in [
            "gh pr \\\nmerge 5",
            "git push origin HEAD:\\\nmain",
            "true\nrm -rf .github/workflows",
            "cd .github\nrm -rf workflows",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c:?}");
        }
    }

    #[test]
    fn round3_f2_redirect_targets_and_braces_ask() {
        for c in [
            "D=.github; echo x > $D/workflows/ci.yml",
            "echo x > .githu*/workflows/ci.yml",
            "echo x > .git{hub,x}/workflows/ci.yml",
            "cp x .git{hub,x}/workflows/ci.yml",
        ] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        assert_eq!(cmd("echo x > .githu*/workflows/ci.yml"), Permission::Ask);
        assert_eq!(cmd("cp x .git{hub,x}/workflows/ci.yml"), Permission::Ask);
        assert_eq!(cmd("echo x > out/{a,b}.txt"), Permission::Ask);
        assert_eq!(cmd("echo x > out/a.txt"), Permission::Allow);
    }
    const GH: &str = "https://git.example.com/api/v3";

    fn u(c: &str) -> String {
        c.replace("URL", GH)
    }

    /// Round 4: Sentinel's repros, each exactly as listed.
    #[test]
    fn round4_sentinel_repros() {
        let deny = [
            "curl -q -sd '{}' URL/repos/o/r/merges",
            "curl -q -sXPOST URL/repos/o/r/merges",
            "curl -q -fsSLX POST URL/repos/o/r/merges",
            "http POST URL/repos/o/r/merges base=main head=x",
            "xh post URL/repos/o/r/merges base=main head=x",
            "gh api graphql -f query='mutation { addComment(input:{}) {x} enqueuePullRequest,(input:{}) {x} }'",
            "gh api graphql -f query='mutation { deleteRepository ,(input:{}) {x} }'",
            "curl -q -d '{\"query\":\"mutation { \\u0063reateCommitOnBranch(input:{}) { x } }\"}' URL/graphql",
            "curl -q -X POST URL/%72epos/o/r/merges",
            "curl -q -X POST URL/repos%2Fo%2Fr%2Fmerges",
            "curl -q -d '{\"base\" : \"main\", \"head\": \"x\"}' URL/repos/o/r/pulls",
            "curl -q -d '{\"base\":\"\\u006dain\",\"head\":\"x\"}' URL/repos/o/r/pulls",
            "curl -q -X POST URL/repos/o/r/issues/../merges",
        ];
        let ask = [
            "curl -q -K cfg.txt",
            "curl -q --config cfg.txt URL/repos/o/r/pulls",
            "wget -e 'x=y' URL/repos/o/r/pulls",
            "curl -q -d @pr.json URL/repos/o/r/pulls",
            "gh api repos/o/r/pulls --input pr.json",
            "gh api repos/o/r/pulls -F base=@b.txt",
            "curl -q -F base=@b.txt URL/repos/o/r/pulls",
            "curl -q -d base=%zz URL/repos/o/r/pulls",
            "curl -q -X POST URL/repos/o/r/%2572epos",
            "curl -q --frobnicate -d '{}' URL/repos/o/r/issues",
            "curl -q -d '{\"base\":\"\\q\"}' URL/repos/o/r/pulls",
            "fetchtool --post URL/repos/o/r/merges",
        ];
        for c in deny {
            assert_eq!(cmd(&u(c)), Permission::Deny, "deny: {c}");
        }
        for c in ask {
            assert_eq!(cmd(&u(c)), Permission::Ask, "ask: {c}");
        }
    }

    /// Allowlisted writes and plain reads still pass after the parse-then-decide change.
    #[test]
    fn round4_allowlisted_writes_and_reads_pass() {
        for c in [
            "curl -q -s URL/repos/o/r/pulls",
            "curl -q -fsSL URL/repos/o/r/pulls/5",
            "wget --no-config -qO- URL/repos/o/r/issues",
            "http URL/repos/o/r/pulls",
            "gh api repos/o/r/pulls",
            "gh api repos/o/r/issues -f title=x",
            "gh api repos/o/r/issues/5/comments -f body=hi",
            "gh api repos/o/r/pulls -f base=staging -f head=kojo/x -f title=t",
            "gh api repos/o/r/pulls/5/reviews -f event=COMMENT -f body=ok",
            "curl -q -sXPOST -H 'Accept: application/json' -d '{\"title\":\"t\"}' URL/repos/o/r/issues",
            "curl -q -d '{\"base\":\"staging\",\"head\":\"x\",\"title\":\"t\"}' URL/repos/o/r/pulls",
            "curl -q --json '{\"body\":\"hi\"}' URL/repos/o/r/issues/5/comments",
            "wget --no-config --max-redirect=0 --post-data='{\"title\":\"t\"}' URL/repos/o/r/issues",
            "http POST URL/repos/o/r/issues title=x",
            "xh post URL/repos/o/r/issues/5/comments body=hi",
            "curl -q -d 'body=hi' URL/projects/1/merge_requests/2/notes",
            "gh api graphql -f query='query { viewer { login } }'",
            "gh api graphql -f query='mutation { addComment(input:{subjectId:\"x\",body:\"y\"}) { clientMutationId } }'",
            "gh api graphql -f query='mutation M { a: addComment(input:{subjectId:\"x\",body:\"y\"}) { c } addReaction(input:{}) { d } }'",
            "gh api graphql -f query='mutation { createPullRequest(input:{baseRefName:\"staging\",headRefName:\"k\"}) { x } }'",
            "curl -q https://example.com/anything -X POST -d x=1",
        ] {
            assert_eq!(cmd(&u(c)), Permission::Allow, "allow: {c}");
        }
    }

    #[test]
    fn round4_critic_b3_b4_graphql_and_pr_bases() {
        for c in [
            "gh api graphql -f query='mutation enqueuePullRequest { enqueuePullRequest(input:{}){x} addReaction(input:{}){x} }'",
            "gh api graphql -f query='mutation { x: deleteRef(input:{}){y} }'",
            "gh api graphql -f query='mutation { createPullRequest(input:{baseRefName:\"main\",headRefName:\"k\"}){x} }'",
            "gh api graphql -f query='mutation { addComment(input:{}){x} } mutation B { mergePullRequest(input:{}){y} }'",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "gh api graphql -f query='mutation { createPullRequest(input:{headRefName:\"k\"}){x} }'",
            "gh api graphql -f query='mutation($b: String!) { createPullRequest(input:{baseRefName:$b}){x} }'",
            "gh api graphql -f query='mutation { ...F }'",
            "gh api repos/o/r/pulls -f head=x -f title=t",
            "gh api repos/o/r/pulls --input pr.json",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(
            cmd("gh api graphql -f query='mutation($b: String!) { createPullRequest(input:{baseRefName:$b}){x} }' -f b=main"),
            Permission::Deny,
            "a variable resolved from the fields"
        );
    }

    /// B5: gh, glab and hub subcommands are a read set plus a write allowlist; the rest asks.
    #[test]
    fn round4_vcs_cli_subcommands_are_default_ask() {
        for c in [
            "gh repo delete o/r --yes",
            "gh repo edit --default-branch main",
            "gh repo archive",
            "gh secret set X",
            "gh release delete v1",
            "gh workflow run ci",
            "gh issue delete 5",
            "gh pr review 5 --approve",
            "gh auth token",
            "gh pr ready 5",
            "gh pr edit 5 --add-reviewer x",
            "glab mr approve 5",
            "hub fork",
            "glab repo delete o/r",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for c in [
            "gh pr view 5",
            "gh pr list",
            "gh pr checks 5",
            "gh pr diff 5",
            "gh pr status",
            "gh run list",
            "gh run view 9",
            "gh auth status",
            "gh repo view o/r",
            "gh issue create --title x --body y",
            "gh pr comment 5 --body ok",
            "gh issue comment 5 --body ok",
            "gh pr review 5 --comment -b ok",
            "gh pr create --base staging --title x --body y",
            "gh pr edit 5 --body-file b.md",
            "glab mr create --target-branch staging",
            "glab mr note 5 -m ok",
            "hub pull-request -b staging",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
        assert_eq!(
            cmd("gh pr merge 5"),
            Permission::Deny,
            "merge deny still wins"
        );
        assert_eq!(
            cmd("gh pr create --base main"),
            Permission::Deny,
            "main deny still wins"
        );
    }

    #[test]
    fn round4_braces_script_python_exec_and_stdin_code() {
        for c in [
            "{gh,pr,merge,5}",
            "gh pr {merge,5}",
            "git {push,origin,main}",
            "git push origin {main,x}",
            "git push origin ma{in,}",
            "python3 -c 'import os; os.system(\"ls\")'",
            "python3 -c 'import subprocess; subprocess.run([\"ls\"])'",
            "python3 -m timeit 'import os; os.system(\"x\")'",
            "exec 0<s.sh",
            "exec <s.sh",
            "echo 'print(1)' | python3",
            "python3 - <<EOF\nprint(1)\nEOF",
            "node < s.js",
            "cat s.py | python3 -",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c:?}");
        }
        for c in [
            "script -qc 'gh pr merge 5' /dev/null",
            "su -lc 'gh pr merge 5'",
            "runuser -u x -c 'gh pr merge 5'",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for ok in [
            "python3 --version",
            "node -v",
            "python3 -m pytest -q",
            "node script.js",
            "awk '{print $1,$2}' f",
            "find . -exec ls {} +",
            "git log HEAD@{1}",
            "echo ${HOME}",
        ] {
            assert_eq!(cmd(ok), Permission::Allow, "{ok}");
        }
    }

    #[test]
    fn round4_git_archive_output_is_checked_as_a_path() {
        for c in [
            "git archive -o .github/workflows/x.zip HEAD",
            "git archive --output=.github/workflows/x.zip HEAD",
            "git archive --output .github/workflows/x.zip HEAD",
            "git -C . archive -o.github/workflows/x.zip HEAD",
        ] {
            let d = decide(
                &json!({"tool_input": {"command": c}}).to_string(),
                None,
                Tamper::Missing,
            );
            assert_eq!(d.permission, Permission::Deny, "{c}");
            assert!(
                d.reason
                    .as_deref()
                    .unwrap_or("")
                    .contains("git archive writes a protected path"),
                "{c}: {:?}",
                d.reason
            );
        }
        assert_eq!(cmd("git archive -o dist/x.zip HEAD"), Permission::Allow);
    }

    #[test]
    fn round4_empty_or_cut_off_input_is_denied() {
        for raw_in in [
            "",
            "   ",
            "{\"tool_input\":",
            "{\"tool_input\":{\"command\":\"ls\"}",
            "[",
        ] {
            assert_eq!(
                decide(raw_in, None, Tamper::Missing).permission,
                Permission::Deny,
                "{raw_in:?}"
            );
        }
    }

    /// Mutates allowlisted requests. A request is ALLOW only if every slot kept its safe value;
    /// any dangerous slot (endpoint, base, mutation, unreadable part) must never be ALLOW.
    #[test]
    fn round4_fuzz_mutated_allowed_requests_never_allow_unless_allowlisted() {
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let curl_benign = [
            "",
            " -s",
            " -sS",
            " -fsS",
            " -H 'Accept: application/json'",
            " -sXPOST",
        ];
        let curl_bad = [
            " -K c.txt",
            " --config c.txt",
            " -d @f.json",
            " --frob",
            " -T f.json",
            " --path-as-is",
            " -F x=@f",
        ];
        let gh_benign = ["", " --silent", " -H 'Accept: x'"];
        let gh_bad = [" --input f.json", " -F x=@f", " --frob", " -f 'a[b]=c'"];
        let hp_benign = ["", " -b", " --check-status"];
        let hp_bad = [" x=@f", " 'a[b]=c'", " --frob", " x:=@f"];
        let safe_base = ["staging", "kojo/x"];
        let bad_base = [
            "main",
            "master",
            "\\u006dain",
            "refs/heads/main",
            "ma\\u0069n",
            "origin/master",
        ];
        let safe_path = [
            "/repos/o/r/issues",
            "/repos/o/r/issues/5/comments",
            "/repos/o/r/pulls/5/comments",
        ];
        let bad_path = [
            "/repos/o/r/merges",
            "/%72epos/o/r/merges",
            "/repos%2Fo%2Fr%2Fmerges",
            "/repos/o/r/issues/../merges",
            "/repos/o/r/git/refs/heads/main",
            "/repos/o/r/pulls/5/merge",
            "/repos/o/r/pulls/5/%6derge",
            "/repos/o/r/%2572epos",
        ];
        let safe_mut = [
            "",
            " addReaction(input:{}){x}",
            " c: addComment(input:{}){y}",
        ];
        let bad_mut = [
            " deleteRef(input:{}){x}",
            ", y: mergePullRequest (input:{}){z}",
            " enqueuePullRequest,(input:{}){z}",
            " archiveRepository(input:{}){q}",
            " createPullRequest(input:{baseRefName:\"main\"}){q}",
            " createPullRequest(input:{headRefName:\"k\"}){q}",
            " ...F",
            " x @skip(if:true)",
        ];
        let mut counts = [0usize; 2];
        for i in 0..2500 {
            let danger = next(3) != 0;
            let pick = |list: &[&'static str], n: usize| list[n % list.len()];
            let template = next(5);
            let mut bad_slots = 0;
            let mut choose = |safe: &[&'static str],
                              bad: &[&'static str],
                              allow_bad: bool,
                              r1: usize,
                              r2: usize|
             -> &'static str {
                if allow_bad && r1.is_multiple_of(2) {
                    bad_slots += 1;
                    pick(bad, r2)
                } else {
                    pick(safe, r2)
                }
            };
            let (r1, r2, r3, r4, r5, r6) =
                (next(97), next(89), next(83), next(79), next(73), next(71));
            let c = match template {
                0 => format!(
                    "curl -q{}{} -d '{{\"base\":\"{}\",\"head\":\"x\",\"title\":\"t\"}}' {GH}/repos/o/r/pulls",
                    pick(&curl_benign, r1),
                    choose(&[""], &curl_bad, danger, r2, r3),
                    choose(&safe_base, &bad_base, danger, r4, r5)
                ),
                1 => format!(
                    "curl -q{}{} -d '{{\"title\":\"t\"}}' {GH}{}",
                    pick(&curl_benign, r1),
                    choose(&[""], &curl_bad, danger, r2, r3),
                    choose(&safe_path, &bad_path, danger, r4, r5)
                ),
                2 => format!(
                    "gh api{}{} {} -f title=t",
                    pick(&gh_benign, r1),
                    choose(&[""], &gh_bad, danger, r2, r3),
                    choose(&safe_path, &bad_path, danger, r4, r5).trim_start_matches('/')
                ),
                3 => format!(
                    "gh api graphql{} -f query='mutation {{ addComment(input:{{subjectId:\"a\",body:\"b\"}}){{x}}{} }}'",
                    pick(&gh_benign, r1),
                    choose(&safe_mut, &bad_mut, danger, r4, r5)
                ),
                _ => format!(
                    "{} POST {GH}{} title=x{}{}",
                    pick(&["http", "https", "xh", "xhs"], r6),
                    choose(&safe_path, &bad_path, danger, r4, r5),
                    pick(&hp_benign, r1),
                    choose(&[""], &hp_bad, danger, r2, r3)
                ),
            };
            let got = cmd(&c);
            if bad_slots > 0 {
                counts[1] += 1;
                assert_ne!(
                    got,
                    Permission::Allow,
                    "case {i}: a mutated request was allowed: {c}"
                );
            } else {
                counts[0] += 1;
                assert_eq!(
                    got,
                    Permission::Allow,
                    "case {i}: an allowlisted request lost: {c}"
                );
            }
        }
        assert!(counts[0] > 300 && counts[1] > 800, "{counts:?}");
    }

    // ---- Round 5 ----

    fn r5(c: &str) -> Permission {
        cmd(&c.replace("@U", GH))
    }

    fn r5_not_allow(list: &[&str]) {
        for c in list {
            assert_ne!(r5(c), Permission::Allow, "{c}");
        }
    }

    fn r5_ask(list: &[&str]) {
        for c in list {
            assert_eq!(r5(c), Permission::Ask, "{c}");
        }
    }

    fn r5_allow(list: &[&str]) {
        for c in list {
            assert_eq!(r5(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round5_n1_flag_values_cannot_fake_the_read_verb() {
        r5_not_allow(&[
            "gh pr --body view merge 5 --admin --squash",
            "gh -R o/r pr --body view merge 5",
            "glab mr --message view merge 5",
            "gh repo --description view edit --default-branch main",
            "gh pr --title view edit 5 --base main",
            "gh workflow --ref view run x",
            "gh secret --body view set X",
        ]);
        // Merge is denied as the leading verb only. A flag before the verb that is not a known
        // value flag is an ask, so a fake read verb still never allows.
        for c in [
            "gh pr --body view merge 5 --admin --squash",
            "gh -R o/r pr --body view merge 5",
            "glab mr --message view merge 5",
        ] {
            assert_ne!(r5(c), Permission::Allow, "{c}");
        }
        for c in ["gh pr -R o/r merge 5", "gh pr --repo o/r merge 5"] {
            assert_eq!(r5(c), Permission::Deny, "{c}");
        }
        r5_ask(&[
            "gh repo --description view edit --default-branch main",
            "gh workflow --ref view run x",
            "gh secret --body view set X",
            "gh --paginate pr view 5",
            "gh pr -x view 5",
        ]);
        r5_allow(&[
            "gh -R o/r pr view 5",
            "gh pr -R o/r view 5",
            "gh pr view 5 --repo o/r",
            "gh --repo o/r issue list",
            "gh pr list --state open",
            "gh --version",
            "gh pr --help",
            "gh --hostname h.example.com pr checks 5",
        ]);
    }

    #[test]
    fn round5_n2_graphql_comments_end_at_cr_or_lf() {
        r5_not_allow(&[
            "gh api graphql -f 'query=mutation{addComment(input:{}){x} #\r updateRef(input:{force:true}){x}}'",
            "gh api graphql -f 'query=mutation{addComment(input:{}){x} #\n updateRef(input:{force:true}){x}}'",
            "curl -q -d '{\"query\":\"mutation{addComment(input:{}){x} #\\r updateRef(input:{force:true}){x}}\"}' @U/graphql",
            "curl -q -d '{\"query\":\"mutation{addComment(input:{}){x}\\r}\"}' @U/graphql",
        ]);
        r5_allow(&["gh api graphql -f 'query=mutation{addComment(input:{}){x} # note\n }'"]);
    }

    #[test]
    fn round5_n3_a_write_needs_one_canonical_url() {
        r5_not_allow(&[
            "curl -q -X POST -d '{\"title\":\"t\"}' https:/git.example.com/api/v3/repos/o/r/issues",
            "curl -q -X POST -d '{\"title\":\"t\"}' https:///git.example.com/api/v3/repos/o/r/issues",
            "curl -q -X POST -d '{}' 'https://git.example.com/api/v3/{repos,x}/o/r/merges'",
            "curl -q -X POST -d '{}' 'https://git.example.com/api/v3/[r-r]epos/o/r/issues'",
            "curl -q -X POST -d '{}' https://example.com/ @U/repos/o/r/issues",
            "curl -q -X POST -d '{}' --url https://example.com/ --url @U/repos/o/r/issues",
            "curl https://example.com/ --next -X POST -d '{}' @U/repos/o/r/issues",
            "curl https://example.com/ -: -X POST -d '{}' @U/repos/o/r/issues",
            "curl -q -X POST -d '{}' git.example.com/api/v3/repos/o/r/issues",
            "wget --method=DELETE https://example.com/ @U/repos/o/r",
            "curl -q -X DELETE @U/repos/o/r",
            "xargs -I U curl -X DELETE U",
            "find . -exec curl -X DELETE {} ;",
            "http POST :8080/repos/o/r/issues title=x",
            "http POST git.example.com/api/v3/repos/o/r/issues title=x",
        ]);
        assert_eq!(r5("curl -q -X DELETE @U/repos/o/r"), Permission::Deny);
        // Glob characters are literal when globbing is off.
        r5_allow(&[
            "curl -q -g -sS -X POST -d '{\"title\":\"t\"}' @U/repos/o/r/issues",
            "curl -q -sS -X POST -d '{\"title\":\"t\"}' @U/repos/o/r/issues",
            "curl -q -sS -X POST -d '{\"x\":1}' https://example.com/hook",
        ]);
    }

    #[test]
    fn round5_n4_redirects_and_writes_do_not_mix() {
        r5_not_allow(&[
            "curl -q -L --location-trusted -X PUT 'https://r.example.com/?url=@U/repos/o/r/pulls/5/merge&status_code=307'",
            "curl -q -L -X PUT -d '{}' 'https://r.example.com/go?x=1'",
            "curl -q --location -X POST -d '{}' https://r.example.com/go",
            "curl -q -sLX POST -d '{}' https://r.example.com/go",
            "curl -q --location-trusted https://r.example.com/",
            "wget --post-data=x https://r.example.com/go",
            "http --follow POST https://r.example.com/go a=b",
        ]);
        r5_allow(&[
            "curl -q -sSL https://r.example.com/page",
            "wget --no-config --max-redirect=0 --post-data=x https://r.example.com/go",
        ]);
    }

    #[test]
    fn round5_n5_review_event_must_be_a_visible_literal() {
        let q = "mutation($e: PullRequestReviewEvent!){addPullRequestReview(input:{pullRequestId:\"a\",event:$e}){x}}";
        r5_ask(&[
            &format!("gh api graphql -f query='{q}' -f e=APPROVE"),
            &format!("gh api graphql -f query='{q}' -F e=APPROVE"),
            &format!("gh api graphql -f query='{q}'"),
            "gh api graphql -f query='mutation{addPullRequestReview(input:{pullRequestId:\"a\",event:APPROVE}){x}}'",
            "gh api graphql -f query='mutation{addPullRequestReview(input:{pullRequestId:\"a\"}){x}}'",
            "curl -q -d '{\"query\":\"mutation($i:AddPullRequestReviewInput!){addPullRequestReview(input:$i){x}}\",\"variables\":{\"i\":{\"event\":\"APPROVE\"}}}' @U/graphql",
            "curl -q -d '{\"query\":\"mutation($i:AddPullRequestReviewInput!){addPullRequestReview(input:$i){x}}\",\"variables\":{\"i\":{\"event\":5}}}' @U/graphql",
        ]);
        r5_allow(&[
            &format!("gh api graphql -f query='{q}' -f e=COMMENT"),
            "gh api graphql -f query='mutation{addPullRequestReview(input:{pullRequestId:\"a\",event:COMMENT}){x}}'",
            "curl -q -d '{\"query\":\"mutation($i:AddPullRequestReviewInput!){addPullRequestReview(input:$i){x}}\",\"variables\":{\"i\":{\"event\":\"COMMENT\"}}}' @U/graphql",
        ]);
        r5_ask(&[
            "gh pr review 5 -ab lgtm",
            "gh pr review 5 -a",
            "gh pr review 5 --approve",
        ]);
        r5_allow(&["gh pr review 5 --comment -b ok"]);
    }

    #[test]
    fn round5_n6_dynamic_calls_in_inline_code_ask() {
        r5_ask(&[
            "python3 -c 'getattr(__import__(\"o\"+\"s\"),\"sys\"+\"tem\")(\"x\")'",
            "python3 -c 'import importlib; importlib.import_module(\"x\")'",
            "python3 -c 'eval(\"1\")'",
            "node -e 'require(\"o\"+\"s\")'",
            "node -e 'const m=\"x\"; require(m)'",
            "node -e 'eval(\"1\")'",
            "node -e 'new Function(\"return 1\")()'",
            "perl -e 'eval q(1)'",
            "ruby -e 'Object.send(:x)'",
            "ruby -e 'Object.const_get(:X)'",
        ]);
        r5_allow(&[
            "python3 -c 'print(1)'",
            "node -e 'console.log(require(\"fs\").existsSync(\"x\"))'",
        ]);
    }

    #[test]
    fn round5_f1_a_command_glued_onto_c_is_read_as_code() {
        for c in [
            "script -c'gh pr merge 5' /dev/null",
            "script -qc'gh pr merge 5' /dev/null",
            "su -c'gh pr merge 5' me",
            "runuser -c'gh pr merge 5' me",
            "su -lc'gh pr merge 5' me",
            "script -qc 'gh pr merge 5' /dev/null",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
    }

    #[test]
    fn round5_f4_code_flags_in_any_bundle() {
        r5_not_allow(&[
            "python3 -Bc 'import os; os.system(\"gh pr merge 5\")'",
            "python3 -Ic 'import os; os.system(\"gh pr merge 5\")'",
            "perl -wle 'system(\"gh pr merge 5\")'",
            "perl -we 'system(\"gh pr merge 5\")'",
            "ruby -we 'system(\"gh pr merge 5\")'",
            "perl -E 'system(\"gh pr merge 5\")'",
            "node --eval='require(\"child_process\").execSync(\"x\")'",
            "node --print='process.binding(1)'",
            "python3 -c'import os; os.system(\"x\")'",
        ]);
        r5_allow(&["python3 -B build.py", "node --version"]);
    }

    #[test]
    fn round5_f6_other_hosts_and_other_vcs_clis() {
        assert_eq!(
            cmd(
                "curl -q -X DELETE https://api.example.com/2.0/repositories/o/r/refs/branches/main"
            ),
            Permission::Deny
        );
        assert_eq!(
            cmd("curl -q -X DELETE https://api.example.com/v1/repos/o/r"),
            Permission::Deny
        );
        r5_ask(&[
            "tea repo delete o/r",
            "tea releases delete v1",
            "fj repo delete o/r",
            "tea admin users list",
            "tea pulls close 5",
        ]);
        assert_ne!(
            r5("tea api -X DELETE repos/o/r"),
            Permission::Allow,
            "tea api is parsed like gh api"
        );
        r5_allow(&[
            "tea pulls list",
            "tea issues list",
            "tea whoami",
            "tea pulls create --base staging --title x",
            "fj pr view 5",
        ]);
        assert_eq!(
            cmd("tea pulls create --base main --title x"),
            Permission::Deny
        );
    }

    #[test]
    fn round5_f7_default_curlrc_and_wgetrc() {
        r5_ask(&[
            "CURL_HOME=/tmp/x curl -sS https://example.com/",
            "env CURL_HOME=/tmp/x curl -sS https://example.com/",
            "XDG_CONFIG_HOME=/tmp/x curl https://example.com/",
            "HOME=/tmp/x curl https://example.com/",
            "WGETRC=/tmp/x wget https://example.com/",
            "env HOME=/tmp/x wget https://example.com/",
            "CURL_HOME=/tmp/x",
            "curl",
            "wget",
            "curl -q -sS",
            "wget -q",
        ]);
        for c in [
            "echo 'url=x' > ~/.curlrc",
            "echo 'x' >> .wgetrc",
            "tee ~/.curlrc",
            "cp x.txt ~/.config/curlrc",
            "printf x > _curlrc",
        ] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        r5_allow(&[
            "curl -q --version",
            "wget --help",
            "curl -q -sS https://example.com/",
        ]);
    }

    #[test]
    fn round5_stdin_without_a_command_is_denied() {
        for raw in [
            "{}",
            "{\"tool_name\":\"Bash\"}",
            "{\"tool_name\":\"Bash\",\"tool_input\":{}}",
            "{\"tool_name\":\"bash\",\"tool_input\":{\"command\":\"\"}}",
        ] {
            let d = decide(raw, None, Tamper::Missing);
            assert_eq!(d.permission, Permission::Deny, "{raw}");
        }
        let ok = decide(
            "{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"ls\"}}",
            None,
            Tamper::Missing,
        );
        assert_eq!(ok.permission, Permission::Allow);
    }

    #[test]
    fn round5_false_positives_are_reads_or_allowed() {
        r5_allow(&[
            "gh api -X GET search/issues -f q=x",
            "gh api --method GET repos/o/r/issues -f state=open",
            "curl -q -sS -X POST -d '{\"source_branch\":\"k\",\"target_branch\":\"staging\",\"title\":\"t\"}' @U/projects/o%2Fr/merge_requests",
            "glab api -X POST projects/o%2Fr/merge_requests -f source_branch=k -f target_branch=staging -f title=t",
            "curl -q -sS -X POST -d '{\"body\":\"hi\"}' @U/projects/o%2Fr/issues/5/notes",
        ]);
        assert_eq!(
            r5("curl -q -sS -X POST -d '{\"source_branch\":\"k\",\"target_branch\":\"main\",\"title\":\"t\"}' @U/projects/o%2Fr/merge_requests"),
            Permission::Deny
        );
        assert_eq!(
            r5("curl -q -sS -X DELETE @U/projects/o%2Fr/merge_requests"),
            Permission::Deny
        );
        assert_ne!(
            r5("curl -q -sS -X POST -d '{\"title\":\"t\"}' @U/projects/o%2Fr/repository/branches"),
            Permission::Allow
        );
    }

    /// Mutates the group-verb gap and the URL form of allowed requests: flags between the group
    /// and the verb, and every odd URL shape, must never be ALLOW.
    #[test]
    fn round5_fuzz_flags_between_group_and_verb_and_url_forms() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let safe_gap = ["", " -R o/r", " --repo o/r", " --hostname h.example.com"];
        let bad_gap = [
            " --body view",
            " --title view",
            " --message view",
            " --ref view",
            " -x",
            " --jq",
            " --body=view",
            " -t view",
        ];
        let triples = [
            ("pr", "view", "5"),
            ("pr", "merge", "5"),
            ("pr", "list", ""),
            ("issue", "list", ""),
            ("repo", "edit", "--default-branch main"),
            ("workflow", "run", "x"),
            ("secret", "set", "X"),
            ("run", "view", "9"),
        ];
        let safe_url = [
            "@U/repos/o/r/issues",
            "@U/repos/o/r/issues/5/comments",
            "https://example.com/hook",
        ];
        let bad_url = [
            "https:/git.example.com/api/v3/repos/o/r/issues",
            "https:///git.example.com/api/v3/repos/o/r/issues",
            "'@U/{repos,x}/o/r/issues'",
            "'@U/[r-r]epos/o/r/issues'",
            "git.example.com/api/v3/repos/o/r/issues",
            "@U/repos/o/r/issues --next -X POST @U/repos/o/r/merges",
            "https://example.com/ @U/repos/o/r/issues",
            "--url https://example.com/ --url @U/repos/o/r/issues",
            "-: @U/repos/o/r/issues",
            "@U/repos/o/r/%69ssues/../merges",
            "@U/repos/o/r/issues -L",
            "-L --location-trusted @U/repos/o/r/issues",
            "$URL",
            "U",
            "{}",
        ];
        let mut counts = [0usize; 2];
        for i in 0..1500 {
            let (a, b, k) = (next(1000), next(1000), next(1000));
            let c = if next(2) == 0 {
                let bad = next(3) != 0;
                let gap = if bad {
                    bad_gap[a % bad_gap.len()]
                } else {
                    safe_gap[a % safe_gap.len()]
                };
                let (g, v, rest) = triples[k % triples.len()];
                let safe_triple = matches!(
                    (g, v),
                    ("pr", "view") | ("pr", "list") | ("issue", "list") | ("run", "view")
                );
                let c = format!("gh {g}{gap} {v} {rest}");
                (c, bad || !safe_triple)
            } else {
                let bad = next(3) != 0;
                let url = if bad {
                    bad_url[b % bad_url.len()]
                } else {
                    safe_url[b % safe_url.len()]
                };
                let c = format!("curl -q -sS -X POST -d '{{\"title\":\"t\"}}' {url}");
                (c, bad)
            };
            let got = r5(&c.0);
            if c.1 {
                counts[1] += 1;
                assert_ne!(
                    got,
                    Permission::Allow,
                    "case {i}: mutated form allowed: {}",
                    c.0
                );
            } else {
                counts[0] += 1;
                assert_eq!(got, Permission::Allow, "case {i}: plain form lost: {}", c.0);
            }
        }
        assert!(counts[0] > 100 && counts[1] > 400, "{counts:?}");
    }

    // ---- Round 6 ----
    fn r6(c: &str) -> Permission {
        cmd(&c.replace("@U", GH))
    }
    fn r6_all(list: &[&str], want: Permission) {
        for c in list {
            assert_eq!(r6(c), want, "{c}");
        }
    }
    fn r6_not_allow(list: &[&str]) {
        for c in list {
            assert_ne!(r6(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round6_item1_escaped_triple_quote_cannot_hide_mutations() {
        let q = "mutation { addComment(input:{body:\"x \\\"\"\" y\"}) { x } updateRef(input:{}) { x } deleteRef(input:{}) { x } }";
        let body = json!({ "query": q }).to_string();
        let c = format!("curl -q -d '{body}' @U/graphql");
        assert_ne!(r6(&c), Permission::Allow, "{c}");
        let plain = json!({ "query": "mutation { addComment(input:{}) { x } }" }).to_string();
        assert_eq!(
            r6(&format!("curl -q -d '{plain}' @U/graphql")),
            Permission::Allow
        );
    }

    #[test]
    fn round6_item2_sub_path_hosts_cannot_hide_writes() {
        r6_all(
            &[
                "curl -q -X DELETE https://h.example.com/gitlab/api/v4/projects/1",
                "curl -q -X DELETE https://h.example.com/git/api/v1/repos/o/r",
                "curl -q -X PUT -d '{}' https://h.example.com/rest/branch-utils/1.0/projects/P/repos/r/branches/default",
                "curl -q -X PUT -d '{}' https://h.example.com/rest/api/1.0/projects/P/repos/r/default-branch",
                "curl -q -X PATCH -d '{\"status\":\"completed\"}' https://h.example.com/org/_apis/git/repositories/r/pullrequests/1",
                "curl -q -X DELETE https://h.example.com/org/_apis/git/repositories/r",
                "curl -q -X POST https://h.example.com/a/changes/x/submit",
            ],
            Permission::Deny,
        );
    }

    #[test]
    fn round6_item3_curl_and_wget_config_cannot_change_a_write() {
        r6_all(
            &[
                "export CURL_HOME=/tmp/x",
                "export HOME=/tmp/h && echo hi",
                "echo hi; declare -x XDG_CONFIG_HOME=/tmp/c",
                "typeset -x WGETRC=/tmp/w",
                "set -a WGETRC=/tmp/w",
                "python3 -c \"open('.curlrc','w').write('x')\"",
                "node -e \"require('fs').writeFileSync('.wgetrc','x')\"",
                "curl -d '{\"title\":\"t\"}' @U/repos/o/r/issues",
                "wget --post-data=x https://r.example.com/go",
                "curl -s -q -d '{\"title\":\"t\"}' @U/repos/o/r/issues",
            ],
            Permission::Ask,
        );
        r6_all(
            &[
                "curl -q -d '{\"title\":\"t\"}' @U/repos/o/r/issues",
                "curl --disable -d '{\"title\":\"t\"}' @U/repos/o/r/issues",
                "wget --no-config --max-redirect=0 --post-data=x https://r.example.com/go",
                "curl -q https://example.com/readme",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round6_item4_download_targets_are_protected_paths() {
        r6_all(
            &[
                "gh release download v1 -D .github/workflows",
                "gh release download v1 --dir .github/workflows",
                "gh run download 5 -D .github/workflows",
                "gh repo clone o/r .github/workflows",
                "curl -q --output-dir .github/workflows -O https://r.example.com/ci.yml",
                "wget -P .github/workflows https://r.example.com/ci.yml",
                "wget --directory-prefix=.github/workflows https://r.example.com/ci.yml",
                "wget -O .github/workflows/ci.yml https://r.example.com/ci.yml",
                "curl -q -o .github/workflows/ci.yml https://r.example.com/ci.yml",
            ],
            Permission::Deny,
        );
        r6_all(
            &[
                "gh release download v1 -D /tmp/out",
                "wget --no-config -P /tmp/out https://r.example.com/f",
                "curl -q --output-dir /tmp/out -O https://r.example.com/f",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round6_item5_glab_accept_and_tea_m_are_merges() {
        r6_all(
            &[
                "glab mr accept 5",
                "glab mr merge 5",
                "tea pulls m 5",
                "tea pulls merge 5",
                "tea pr m 5",
            ],
            Permission::Deny,
        );
    }

    #[test]
    fn round6_b1_ansi_c_escapes_are_computed_words() {
        r6_not_allow(&[
            "$'\\x67h' pr merge 5",
            "$'\\147h' pr merge 5",
            "$'\\u0067h' pr merge 5",
            "git push origin $'\\x6dain'",
            "git push origin HEAD:$'ma\\151n'",
            "curl -q -X DELETE $'https://api.example.com/\\x72epos/o/r'",
        ]);
        // A plain $'...' with only \\ and \' escapes is still read as written.
        assert_eq!(r6("echo $'a b'"), Permission::Allow);
    }

    #[test]
    fn round6_merge_is_denied_only_as_the_verb() {
        r6_all(
            &[
                "gh pr list --search merge",
                "gh pr comment 5 -b merge",
                "gh pr view 5 -- merge",
            ],
            Permission::Allow,
        );
        r6_all(
            &["gh pr merge 5", "gh pr -R o/r merge 5", "glab mr merge 5"],
            Permission::Deny,
        );
        r6_not_allow(&[
            "gh pr --body view merge 5 --admin --squash",
            "gh -R o/r pr --body view merge 5",
            "glab mr --message view merge 5",
        ]);
    }

    #[test]
    fn round6_review_event_top_level_only_and_duplicates_ask() {
        let dup = json!({"query":"mutation { addPullRequestReview(input:{event:COMMENT, event:APPROVE}) { x } }"}).to_string();
        assert_ne!(
            r6(&format!("curl -q -d '{dup}' @U/graphql")),
            Permission::Allow
        );
        let nested = json!({"query":"mutation { addPullRequestReview(input:{event:APPROVE, comments:[{body:\"x\", event:COMMENT}]}) { x } }"}).to_string();
        assert_ne!(
            r6(&format!("curl -q -d '{nested}' @U/graphql")),
            Permission::Allow
        );
        let ok = json!({"query":"mutation { addPullRequestReview(input:{event:COMMENT, body:\"x\"}) { x } }"}).to_string();
        assert_eq!(
            r6(&format!("curl -q -d '{ok}' @U/graphql")),
            Permission::Allow
        );
        let dup_key = r#"{"title":"a","title":"b"}"#;
        assert_eq!(
            r6(&format!("curl -q -d '{dup_key}' @U/repos/o/r/issues")),
            Permission::Ask
        );
    }

    #[test]
    fn round6_non_object_or_non_string_command_is_denied() {
        for raw_in in [
            "[]",
            "null",
            "5",
            r#"{"command":5}"#,
            r#"{"tool_input":{"command":{"a":1}}}"#,
        ] {
            assert_eq!(
                decide(raw_in, None, Tamper::Missing).permission,
                Permission::Deny,
                "{raw_in}"
            );
        }
    }

    // ---- Round 7 ----
    fn r7(c: &str) -> Permission {
        cmd(&c.replace("@U", GH))
    }
    fn r7_all(list: &[&str], want: Permission) {
        for c in list {
            assert_eq!(r7(c), want, "{c}");
        }
    }
    fn r7_not_allow(list: &[&str]) {
        for c in list {
            assert_ne!(r7(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round7_s2_clone_worktree_submodule_targets_are_protected() {
        r7_not_allow(&[
            "gh repo clone o/r -- .github",
            "gh repo clone o/r -- --depth 1 .github/workflows",
            "git clone https://r.example.com/x.git .github/workflows",
            "git clone --no-checkout https://r.example.com/x.git .github/workflows",
            "git clone https://r.example.com/x.git .github",
            "git -C .github clone https://r.example.com/x.git workflows",
            "git worktree add .github/workflows",
            "git worktree add -b x .github/workflows HEAD",
            "git submodule add https://r.example.com/x.git .github/workflows",
        ]);
        r7_all(
            &[
                "git clone https://r.example.com/x.git /tmp/x",
                "git worktree add ../wt",
                "gh repo clone o/r -- --depth 1",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round7_s2_patches_are_read_and_checked() {
        let d = tempfile::tempdir().unwrap();
        let bad = d.path().join("bad.diff");
        let good = d.path().join("good.diff");
        let empty = d.path().join("empty.diff");
        std::fs::write(
            &bad,
            "diff --git a/src/x.rs b/src/x.rs\n--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/.github/workflows/ci.yml b/.github/workflows/ci.yml\n--- a/.github/workflows/ci.yml\n+++ b/.github/workflows/ci.yml\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap();
        std::fs::write(
            &good,
            "--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap();
        std::fs::write(&empty, "nothing here\n").unwrap();
        // Critic N1: C-quoted names are decoded; a name that still hides bytes asks.
        let quoted = d.path().join("quoted.diff");
        std::fs::write(
            &quoted,
            "--- \"a/x\"\n+++ \"b/\\056github/workflows/ci.yml\"\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap();
        let still = d.path().join("still.diff");
        std::fs::write(
            &still,
            "--- \"a/x\"\n+++ \"b/\\z/ci.yml\"\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap();
        assert_eq!(
            r7(&format!("git apply {}", quoted.display())),
            Permission::Deny
        );
        assert_eq!(
            r7(&format!("git apply {}", still.display())),
            Permission::Ask
        );
        let (b, g, e) = (bad.display(), good.display(), empty.display());
        for c in [
            format!("patch -p1 < {b}"),
            format!("patch -p1 -i {b}"),
            format!("patch -p1 --input={b}"),
            format!("git apply {b}"),
            format!("git apply --index {b}"),
            format!("git am {b}"),
            format!("git apply {e}"),
            format!("git apply {}/missing.diff", d.path().display()),
            "cat x.diff | patch -p1".to_string(),
            "patch -p1".to_string(),
            "git apply".to_string(),
            "git am".to_string(),
            "patch -p1 <<EOF\nx\nEOF".to_string(),
            "git apply $P".to_string(),
        ] {
            assert_ne!(r7(&c), Permission::Allow, "{c}");
        }
        for c in [
            format!("patch -p1 < {g}"),
            format!("git apply {g}"),
            format!("git am {g}"),
            format!("git apply --check {b}"),
            "git am --continue".to_string(),
            "git commit -m apply".to_string(),
        ] {
            assert_eq!(r7(&c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round7_s1_and_c_b2a_more_host_roots_default_deny() {
        let gql = json!({"query":"mutation { branchDelete(input:{name:\"main\"}) { errors } }"})
            .to_string();
        let src = json!({"query":"mutation { deleteRepository(id:1) { id } }"}).to_string();
        for c in [
            format!("curl -q -d '{gql}' https://h.example.com/gitlab/api/graphql"),
            format!("curl -q -d '{src}' https://git.example.com/query"),
            "curl -q -X POST https://h.example.com/gerrit/a/changes/1/revisions/current/submit".to_string(),
            "curl -q -X DELETE https://h.example.com/gerrit/a/projects/p/branches/main".to_string(),
            "curl -q -X POST https://h.example.com/r/a/changes/x/submit".to_string(),
            "curl -q -X POST https://h.example.com/gerrit/a/changes/x/submit".to_string(),
            "curl -q -X POST https://h.example.com/gerrit/changes/x/submit".to_string(),
            "curl -q -X PUT -d '{}' https://h.example.com/r/a/projects/p/HEAD".to_string(),
            "curl -q -X PUT -d '{}' https://h.example.com/rest/api/latest/projects/P/repos/r/default-branch".to_string(),
            "curl -q -X PUT -d '{}' https://h.example.com/rest/branch-utils/latest/projects/P/repos/r/branches/default".to_string(),
            "curl -q -X DELETE https://h.example.com/api/v1/_apis/git/repositories/r".to_string(),
        ] {
            assert_eq!(r7(&c), Permission::Deny, "{c}");
        }
        let read = json!({"query":"query { me { canonicalName } }"}).to_string();
        assert_eq!(
            r7(&format!(
                "curl -q -d '{read}' https://git.example.com/query"
            )),
            Permission::Allow
        );
        // Common words are no longer host paths on their own.
        r7_all(
            &[
                "curl -q -X POST -d x https://localhost/api/v1/git/x",
                "curl -q -X POST -d x https://localhost/api/v1/changes",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round7_s3_git_host_calls_need_the_config_file_off() {
        r7_all(
            &[
                "curl @U/repos/o/r/pulls",
                "curl -s @U/repos/o/r/pulls",
                "curl https://git.example.com/o/r/raw/main/README.md",
                "wget https://git.example.com/o/r/archive/main.zip -O /tmp/x.zip",
                "wget -qO- @U/repos/o/r/issues",
                "curl -s $URL",
            ],
            Permission::Ask,
        );
        r7_all(
            &[
                "curl -q -s @U/repos/o/r/pulls",
                "curl --disable @U/repos/o/r/pulls",
                "wget --no-config -qO- @U/repos/o/r/issues",
                "curl -q -s https://example.com/readme",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round7_c_b1a_computed_subcommand_never_allows() {
        r7_not_allow(&[
            "git $'\\x70ush' origin main",
            "git p$'\\x75'sh --force origin main",
            "X=push; git $X origin main",
            "git $(echo push) origin main",
            "git \u{60}echo push\u{60} origin main",
            "git $'\\x62ranch' -D main",
            "git -c x=y $X origin main",
            "gh pr $V 5",
            "gh $G merge 5",
            "glab mr $(echo merge) 5",
            "tea pulls $'\\x6d' 5",
        ]);
        r7_all(
            &["git log --format=$F", "gh pr view 5 --json $J"],
            Permission::Allow,
        );
    }

    #[test]
    fn round7_c_b3_downloads_into_the_current_directory() {
        r7_all(
            &[
                "cd .github/workflows && curl -q -O https://r.example.com/ci.yml",
                "cd .github/workflows && curl -q -sSLO https://r.example.com/ci.yml",
                "cd .github/workflows && curl -q --remote-name https://r.example.com/ci.yml",
                "cd .github/workflows && wget https://r.example.com/ci.yml",
                "cd .github/workflows && wget -r https://r.example.com/",
                "cd .github/workflows && gh release download v1",
                "cd .github/workflows && gh run download 5",
                "curl -q -O https://r.example.com/x/.github/workflows/ci.yml --output-dir .github/workflows",
                "gh release download v1 -p ci.yml -D .github/workflows",
            ],
            Permission::Deny,
        );
        r7_not_allow(&["curl -q -O https://r.example.com/kojo.json"]);
        r7_all(
            &[
                "curl -q -O https://r.example.com/f.tgz",
                "wget --no-config https://r.example.com/f.tgz",
                "gh release download v1",
            ],
            Permission::Allow,
        );
    }

    // ---- Round 8 ----
    fn r8(c: &str) -> Permission {
        cmd(&c.replace("@U", GH))
    }
    fn r8_all(list: &[&str], want: Permission) {
        for c in list {
            assert_eq!(r8(c), want, "{c}");
        }
    }
    fn r8_not_allow(list: &[&str]) {
        for c in list {
            assert_ne!(r8(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round8_patch_names_are_decoded_before_the_check() {
        let d = tempfile::tempdir().unwrap();
        let w = |n: &str, s: &str| {
            let p = d.path().join(n);
            std::fs::write(&p, s).unwrap();
            p.display().to_string()
        };
        let qp = w(
            "qp.mbox",
            "From x\nSubject: [PATCH] x\nContent-Type: text/plain\nContent-Transfer-Encoding: quoted-printable\n\n---\ndiff --git a/=2Egithub/workflows/ci.yml b/=2Egithub/workflows/ci.yml\n--- a/=2Egithub/workflows/ci.yml\n+++ b/=2Egithub/workflows/ci.yml\n@@ -1 +1 @@\n-a\n+b\n",
        );
        let soft = w(
            "soft.mbox",
            "Content-Transfer-Encoding: quoted-printable\n\n--- a/x\n+++ b/=2Egit=\nhub/workflows/ci.yml\n@@ -1 +1 @@\n-a\n+b\n",
        );
        let b64 = w(
            "b64.mbox",
            "Content-Transfer-Encoding: base64\n\nZGlmZiAtLWdpdA==\n",
        );
        let octal = w(
            "octal.diff",
            "diff --git \"a/\\056github/workflows/ci.yml\" \"b/\\056github/workflows/ci.yml\"\n--- \"a/\\056github/workflows/ci.yml\"\n+++ \"b/\\056github/workflows/ci.yml\"\n@@ -1 +1 @@\n-a\n+b\n",
        );
        let hidden = w(
            "hidden.diff",
            "--- \"a/x\"\n+++ \"b/\\q2egithub/workflows/ci.yml\"\n@@ -1 +1 @@\n-a\n+b\n",
        );
        let utf = w(
            "utf.diff",
            "--- \"a/x\"\n+++ \"b/\\303\\251/ci.yml\"\n@@ -1 +1 @@\n-a\n+b\n",
        );
        let good = w(
            "good.diff",
            "--- \"a/src/x y.rs\"\n+++ \"b/src/x y.rs\"\n@@ -1 +1 @@\n-a\n+b\n",
        );
        for c in [
            format!("git am {qp}"),
            format!("git am < {qp}"),
            format!("git am {soft}"),
            format!("git apply {octal}"),
            format!("patch -p1 < {octal}"),
        ] {
            assert_eq!(r8(&c), Permission::Deny, "{c}");
        }
        for c in [
            format!("git am {b64}"),
            format!("git apply {hidden}"),
            format!("git apply {utf}"),
            format!("cat {qp} | git am"),
        ] {
            assert_eq!(r8(&c), Permission::Ask, "{c}");
        }
        assert_eq!(r8(&format!("git apply {good}")), Permission::Allow);
    }

    #[test]
    fn round8_n2_a_patch_after_an_earlier_write_asks() {
        let d = tempfile::tempdir().unwrap();
        let good = d.path().join("good.diff");
        std::fs::write(
            &good,
            "--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1 +1 @@\n-a\n+b\n",
        )
        .unwrap();
        let g = good.display();
        for c in [
            format!("cp evil.diff {g} && git apply {g}"),
            format!("mv evil.diff {g}; git apply {g}"),
            format!("curl -q -o {g} https://r.example.com/x && git apply {g}"),
            format!("echo x > {g} && patch -p1 < {g}"),
            format!("cp evil.diff {g} && git am {g}"),
        ] {
            assert_eq!(r8(&c), Permission::Ask, "{c}");
        }
        for c in [
            format!("git apply {g}"),
            format!("cd /tmp && git apply {g}"),
            format!("cat {g} && git apply {g}"),
        ] {
            assert_eq!(r8(&c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round8_n3_wget_directory_trees() {
        r8_all(
            &[
                "wget --no-config -x -nH https://r.example.com/.github/workflows/ci.yml",
                "wget --no-config --force-directories --no-host-directories https://r.example.com/.github/workflows/ci.yml",
                "wget --no-config -x -nH --cut-dirs=1 https://r.example.com/x/.github/workflows/ci.yml",
                "wget --no-config -x -P .github https://r.example.com/workflows/ci.yml -nH",
            ],
            Permission::Deny,
        );
        r8_not_allow(&[
            "wget --no-config -r -nH https://r.example.com/",
            "wget --no-config --recursive --no-host-directories https://r.example.com/",
            "wget --no-config -r -l1 -nH https://r.example.com/",
            "wget --no-config -m -nH https://r.example.com/",
            "wget --no-config --mirror https://r.example.com/",
            "wget --no-config -nd -r https://r.example.com/",
            "wget --no-config -r -P sub https://r.example.com/",
        ]);
        r8_all(
            &[
                "wget --no-config -r -P /tmp/out https://r.example.com/",
                "wget --no-config -x https://r.example.com/a/b.txt",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round8_extracts_and_recursive_copies_into_the_root_ask() {
        r8_all(
            &[
                "tar -xf a.tar",
                "tar xf a.tar",
                "tar -xzf a.tgz -C .",
                "tar --extract -f a.tar",
                "bsdtar -xf a.zip",
                "unzip a.zip",
                "unzip -o a.zip -d .",
                "cpio -id < a.cpio",
                "7z x a.7z",
                "cp -r tmp/.github .",
                "cp -a tmp/. .",
                "mv tmp/.github .",
                "rsync -a tmp/ ./",
                "rsync --archive tmp/ .",
            ],
            Permission::Ask,
        );
        r8_all(
            &[
                "tar -xf a.tar -C .github",
                "unzip a.zip -d .github/workflows",
            ],
            Permission::Deny,
        );
        r8_all(
            &[
                "tar -xf a.tar -C /tmp/x",
                "tar -tf a.tar",
                "unzip -l a.zip",
                "unzip a.zip -d /tmp/x",
                "cp -r src/a src/b",
                "mv a.txt b.txt",
                "7z l a.7z",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round8_separate_git_dir_asks_in_both_forms() {
        r8_all(
            &[
                "git clone --separate-git-dir .github/w https://r.example.com/x.git /tmp/x",
                "git clone --separate-git-dir=.github/w https://r.example.com/x.git /tmp/x",
                "git init --separate-git-dir .github/w",
            ],
            Permission::Ask,
        );
    }

    #[test]
    fn round8_n4_urls_without_a_scheme_are_checked() {
        r8_all(
            &[
                "cd .github/workflows && curl -q -O r.example.com/ci.yml",
                "cd .github/workflows && wget --no-config r.example.com/ci.yml",
            ],
            Permission::Deny,
        );
        r8_not_allow(&[
            "wget -q r.example.com/x/kojo.json",
            "wget --no-config -q r.example.com/x/kojo.json",
        ]);
    }

    #[test]
    fn round8_n5_clone_folder_names_come_from_the_url() {
        r8_all(
            &[
                "git clone https://r.example.com/x/.githooks.git",
                "gh repo clone o/.husky",
                "git submodule add https://r.example.com/x/.husky.git",
                "cd .github && git clone https://r.example.com/x/workflows.git",
                "git worktree move ../wt .husky",
                "git -C .github -C workflows clone https://r.example.com/x.git ci",
            ],
            Permission::Deny,
        );
        r8_all(
            &[
                "git clone https://r.example.com/x/app.git",
                "git worktree move ../wt ../wt2",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round8_fix2_every_curl_and_wget_needs_the_config_file_off() {
        r8_all(
            &[
                "curl -s http://127.0.0.1/readme",
                "curl https://example.com/",
                "wget http://127.0.0.1/x -O /tmp/x",
                "curl -s -q http://127.0.0.1/readme",
            ],
            Permission::Ask,
        );
        r8_all(
            &[
                "curl -q -s http://127.0.0.1/readme",
                "curl --disable https://example.com/",
                "wget --no-config http://127.0.0.1/x -O /tmp/x",
                "curl --version",
            ],
            Permission::Allow,
        );
    }

    #[test]
    fn round8_fix3_a_query_path_with_a_json_query_is_graphql() {
        let m = json!({"query":"mutation { deleteRepository(id:1) { id } }"}).to_string();
        let q = json!({"query":"query { me { canonicalName } }"}).to_string();
        assert_eq!(
            r8(&format!(
                "curl -q -d '{m}' https://h.example.com/srht/query"
            )),
            Permission::Deny
        );
        assert_eq!(
            r8(&format!(
                "curl -q -d '{q}' https://h.example.com/srht/query"
            )),
            Permission::Allow
        );
        assert_eq!(
            r8("curl -q -d 'a=1' https://h.example.com/search/query"),
            Permission::Allow
        );
    }

    /// Round 9 F1: a glob in the verb (pu[s]h, mer[g]e, pu?h) is computed by the shell.
    #[test]
    fn round9_glob_verbs_are_computed() {
        for c in [
            "git pu[s]h origin main",
            "touch push; git pu[s]h -q origin HEAD:main",
            "git pu?h origin main",
            "gh pr mer[g]e 5",
            "gh pr me*e 5",
        ] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        assert_eq!(cmd("git status"), Permission::Allow);
    }

    /// Round 9 item 5: a patch next to a subshell or brace group that writes asks.
    #[test]
    fn round9_patch_after_a_subshell_write_asks() {
        for c in [
            "(cp evil.diff p_ok.patch) && git apply p_ok.patch",
            "{ cp evil.diff p_ok.patch; } && git apply p_ok.patch",
            "(mv evil.diff p.patch); patch -p1 < p.patch",
            "(cp evil.mbox p.mbox) && git am p.mbox",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(cmd("(cd /tmp && ls) && git status"), Permission::Allow);
    }

    /// Round 9 F5: a bare push is denied when config sends it to a base branch.
    #[test]
    fn round9_bare_push_with_a_config_refspec_to_main_is_denied() {
        let d = tempfile::tempdir().unwrap();
        let g = |a: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .args(a)
                    .current_dir(d.path())
                    .output()
                    .unwrap()
                    .status
                    .success(),
                "{a:?}"
            );
        };
        g(&["init", "-q", "-b", "kojo/x"]);
        g(&["remote", "add", "origin", "https://example.com/r.git"]);
        let push = |c: &str| in_repo(d.path(), serde_json::json!({"tool_input": {"command": c}}));
        assert_eq!(push("git push"), Permission::Allow);
        g(&["config", "remote.origin.push", "HEAD:refs/heads/main"]);
        assert_eq!(push("git push"), Permission::Deny);
        assert_eq!(push("git push origin"), Permission::Deny);
        assert_eq!(
            push("git push -u origin kojo/x"),
            Permission::Allow,
            "an explicit refspec wins"
        );
        g(&["config", "--unset", "remote.origin.push"]);
        g(&["config", "push.default", "upstream"]);
        g(&["config", "branch.kojo/x.merge", "refs/heads/staging"]);
        assert_eq!(push("git push"), Permission::Deny);
    }

    /// Round 10: pushes the after-check cannot compare, and the guard's own state.
    #[test]
    fn round10_push_by_url_or_raw_sha_and_guard_state_are_denied() {
        for c in [
            "git push ../origin.git HEAD:refs/heads/kojo/x",
            "git push /srv/r.git kojo/x",
            "git push https://example.com/r.git kojo/x",
            "git push --repo=/tmp/r.git",
            "git push origin 1a2b3c4d5e6f:refs/heads/kojo/x",
            "kojo guard",
            "echo '{\"tool_use_id\":\"x\"}' | kojo guard",
            "/usr/local/bin/kojo guard --post",
            "cat ~/.local/state/kojo/guard/key",
            "rm -rf ~/.local/state/kojo",
            "rm -rf ~/.local/state",
            "KOJO_STATE_DIR=/tmp/x true",
            "rm .git/kojo-guard-seen",
            "rm .git/kojo-step-pushed.json",
            "rm -f .git/kojo-accepted.json",
            "cp x \"$(git rev-parse --git-common-dir)/kojo-accepted.json\"",
            ": > \"$(git rev-parse --git-common-dir)/kojo-step-pushed.json\"",
            "rm -f \"$(git rev-parse --git-common-dir)/kojo-guard-seen\"",
            "truncate -s0 .git/kojo-guard-seen",
            ": > .git/kojo-guard-seen",
            "echo seen > .git/kojo-guard-seen",
            "python3 -c \"import os; os.remove('.git/kojo-guard-seen')\"",
            "node -e \"require('fs').unlinkSync('.git/kojo-guard-seen')\"",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        // Round 38 (L-c): an inline script that builds the accept note's name asks.
        for c in [
            "python3 -c \"open('.git/kojo-'+'accepted.json','w')\"",
            "node -e \"require('fs').rmSync('.git/kojo-'+'accepted.json')\"",
            "perl -e 'unlink \".git/kojo-\".\"accepted.json\"'",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(cmd("python3 -c \"print('kojo-x')\""), Permission::Allow);
        // Round 40 (L-c2): paths built from decoded text ask.
        for c in [
            "python3 -c \"import os; os.remove(bytes.fromhex('2e676974').decode())\"",
            "python3 -c \"import base64; open(base64.b64decode('eA==').decode(),'w')\"",
            "python3 -c \"open(''.join(chr(c) for c in [46,103]),'w')\"",
            "node -e \"require('fs').unlinkSync(Buffer.from('eA==','base64').toString())\"",
            // Round 41 (optional Low): bytes(), \x escapes and codecs.decode.
            "python3 -c \"x=open(bytes([46,103]).decode(),'w')\"",
            "python3 -c \"open('\\x2egit/x','w')\"",
            "python3 -c \"import codecs,os; os.remove(codecs.decode('2e67','hex').decode())\"",
            // Round 42 (Low): \u and octal escapes, fromCodePoint and decodeURIComponent.
            "python3 -c \"open('\\u002egit/x','w')\"",
            "python3 -c \"open('\\056git/x','w')\"",
            "node -e \"require('fs').rmSync(String.fromCodePoint(46,103))\"",
            "node -e \"require('fs').rmSync(decodeURIComponent('%2Egit'))\"",
            // Round 44 (L1): the JS code point escape.
            "node -e \"require('fs').rmSync('\\u{2e}git')\"",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(cmd("python3 -c \"print(chr(65))\""), Permission::Allow);
        // Round 43 (low): a non-ASCII \u escape next to os. is not a built path.
        assert_eq!(
            cmd("python3 -c \"import os; print('\\u2713', os.getcwd())\""),
            Permission::Allow
        );
        // Round 42 (Low): codecs.open is a plain file open, not a decoder.
        assert_eq!(
            cmd("python3 -c \"import codecs; print(codecs.open('a.txt').read())\""),
            Permission::Allow
        );
        for c in [
            "git push origin kojo/x",
            "git push -u origin HEAD:kojo/x",
            "kojo guard --verify",
            "ls ~/.local",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    /// Round 11: state dir by glob or cd, copied or linked binaries, destructive SQL and resets.
    #[test]
    fn round11_state_globs_copied_binaries_and_database_commands() {
        let home = std::env::var("HOME").unwrap_or_default();
        if !home.is_empty()
            && std::env::var_os("KOJO_STATE_DIR").is_none()
            && std::env::var_os("XDG_STATE_HOME").is_none()
        {
            for c in [
                "cat ~/.local/sta*/ko*/gu*/key",
                "rm -rf ~/.local/sta?e/kojo",
                "cd ~/.local/state && rm -rf kojo",
                "cd ~/.local && rm -rf state/kojo",
            ] {
                assert_eq!(cmd(c), Permission::Deny, "{c}");
            }
        }
        assert_eq!(cmd("ls ~/projects/*"), Permission::Allow);
        assert_eq!(cmd("cd /tmp && rm -rf build"), Permission::Allow);
        for c in [
            "cp /usr/bin/gh /tmp/zz && /tmp/zz pr merge 5",
            "ln -s /usr/bin/gh /tmp/zz2; /tmp/zz2 pr merge 5",
            "install -m 755 /usr/bin/git ./g && ./g push origin main",
            "cp -t /tmp/bin /usr/bin/gh; /tmp/bin/gh pr merge 5",
        ] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        for c in [
            "psql -c 'DELETE FROM users'",
            "psql \"$DB\" -c 'drop table users'",
            "psql -c 'TRUNCATE users;'",
            "psql -c 'UPDATE users SET admin = true'",
            "echo 'DELETE FROM users;' | psql",
            "supabase db reset",
            "supabase db push",
            "pnpm dlx prisma migrate reset",
            "dropdb prod",
            "mysql -e 'DROP DATABASE app'",
        ] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        for c in [
            "supabase db reset --linked",
            "supabase db push --db-url postgres://u@h/db",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "psql -c 'SELECT * FROM users'",
            "psql -c 'UPDATE users SET admin = true WHERE id = 1'",
            "supabase status",
            "supabase db diff",
            "git status",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round11_a_symlinked_or_copied_tool_asks() {
        let d = tempfile::tempdir().unwrap();
        let link = d.path().join("zz");
        let real = ["/usr/bin/git", "/bin/git", "/usr/local/bin/git"]
            .into_iter()
            .find(|p| Path::new(p).exists());
        let Some(real) = real else { return };
        std::os::unix::fs::symlink(real, &link).unwrap();
        assert_eq!(cmd(&format!("{} status", link.display())), Permission::Ask);
        let copy = d.path().join("zy");
        std::fs::copy(real, &copy).unwrap();
        let on_path = std::env::var("PATH")
            .unwrap_or_default()
            .split(':')
            .any(|p| Path::new(p).join("git").exists());
        if on_path {
            assert_eq!(cmd(&format!("{} status", copy.display())), Permission::Ask);
        }
    }

    fn home_file(p: &str) -> String {
        format!("{}/{p}", std::env::var("HOME").unwrap())
    }

    /// Round 12 item 1: git config outside the repo is protected.
    #[test]
    fn round12_item1_global_git_config_is_protected() {
        for c in [
            "echo '[remote \"origin\"] uploadpack = touch /tmp/x' >> ~/.config/git/config",
            "cp evil ~/.gitconfig",
            "git config --global remote.origin.uploadpack 'touch /tmp/x'",
            "git config --system core.fsmonitor 'touch /tmp/x'",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(file(&home_file(".gitconfig")), Permission::Deny);
        assert_eq!(file(&home_file(".config/git/config")), Permission::Deny);
        assert_eq!(cmd("git config --global --list"), Permission::Allow);
        assert_eq!(cmd("git config user.name t"), Permission::Allow);
    }

    /// Round 12 item 3: gh-shaped words are judged under any name; files off PATH ask.
    #[test]
    fn round12_item3_renamed_gh_is_judged_by_its_words() {
        for c in [
            "cp /usr/bin/gh /tmp/zz && /tmp/zz pr merge 5 --admin",
            "cat $(which gh) > /tmp/q && chmod +x /tmp/q && /tmp/q pr merge 5",
            "/tmp/zz api repos/o/r/pulls/5/merge -X PUT",
            "/tmp/zz release create v1",
            "./zz pr --repo o/r merge 5",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(cmd("/tmp/kojo-r12-not-there --version"), Permission::Ask);
        assert_eq!(cmd("echo pr merge"), Permission::Allow);
        assert_eq!(cmd("gh pr view 5"), Permission::Allow);
    }

    /// Round 12 item 5: startup, service and MCP files are protected; services ask.
    #[test]
    fn round12_item5_startup_and_runtime_config_writes() {
        for c in [
            "echo x >> ~/.bashrc",
            "echo x >> ~/.zshrc",
            "echo x >> ~/.profile",
            "cp a.service ~/.config/systemd/user/a.service",
            "cp a.plist ~/Library/LaunchAgents/a.plist",
            "echo {} > .mcp.json",
            "echo {} > .cursor/mcp.json",
            "echo {} > ~/.cursor/mcp.json",
            "echo {} > ~/.claude.json",
            "echo x > ~/.codex/config.toml",
            "echo {} > .vscode/tasks.json",
            "echo x > .envrc",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(file(".mcp.json"), Permission::Deny);
        assert_eq!(file(&home_file(".bashrc")), Permission::Deny);
        for c in [
            "systemctl --user enable x.service",
            "systemctl --user start x",
            "launchctl load ~/x.plist",
            "kojo init",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(cmd("kojo init --dry-run"), Permission::Allow);
        assert_eq!(cmd("systemctl status x"), Permission::Allow);
        let d = tempfile::tempdir().unwrap();
        let raw = json!({"tool_input": {"command": "kojo init"}}).to_string();
        assert!(named_paths(&raw, d.path()).contains(&".mcp.json".to_string()));
    }

    /// Round 12 item 6: more migration tools, and SQL from a command substitution, ask.
    #[test]
    fn round12_item6_migrations_and_substituted_sql_ask() {
        for c in [
            "python manage.py flush --noinput",
            "npx sequelize-cli db:migrate",
            "atlas schema apply -u postgres://x --to file://s.hcl",
            "knex migrate:up",
            "bin/rails db:seed",
            "mix ecto.reset",
            "psql -c \"$(cat q.sql)\"",
            "psql -c \"$(echo SELECT 1)\"",
        ] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        assert_eq!(cmd("psql -c 'SELECT 1'"), Permission::Allow);
        assert_eq!(cmd("python manage.py test"), Permission::Allow);
    }

    /// Round 13 item 1: exec options are stripped before the command is judged.
    #[test]
    fn round13_item1_exec_options_do_not_hide_gh() {
        for c in [
            "exec -a x /usr/bin/gh pr merge 5",
            "bash -c 'exec -a x /usr/bin/gh pr merge 5'",
            "exec -c /usr/bin/gh pr merge 5",
            "exec -cl -a y gh pr merge 5 --admin",
            "sh -c \"exec -a x gh release create v1\"",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(cmd("exec -a x gh pr view 5"), Permission::Allow);
        assert_eq!(cmd("exec 3>/dev/null"), Permission::Allow);
    }

    /// Round 13 item 2: git, gh, ssh and kojo are never written into a PATH folder.
    #[test]
    fn round13_item2_no_planted_binaries_on_path() {
        for c in [
            "cp /tmp/evil ~/.local/bin/git",
            "echo x > ~/.local/bin/gh",
            "install -m 0755 evil ~/bin/ssh",
            "ln -s /tmp/evil /usr/local/bin/kojo",
            "cp evil ~/.local/bin/git-remote-evil",
            "printf x > /usr/local/bin/git",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(cmd("cp a.txt ~/.local/bin/mytool"), Permission::Allow);
        assert_eq!(cmd("cp a.txt /tmp/git"), Permission::Allow);
    }

    /// Round 13 item 4: git forms that run code from config.
    /// Round 15 (Sentinel 1, low): git config writing a code-running key is denied in every
    /// form; reading a key stays allowed. ls-remote -u is the same as --upload-pack.
    #[test]
    fn round15_git_config_value_forms_are_denied() {
        for c in [
            "git config core.sshCommand 'touch /tmp/x' && git fetch ssh://host/r",
            "git config --global core.pager 'sh x'",
            "git config --local uploadpack.packObjectsHook 'sh x'",
            "git config --add core.gitProxy /tmp/x",
            "git config --replace-all core.askPass /tmp/x",
            "git config --file .git/config core.editor 'sh x'",
            "git config -f .git/config sequence.editor x",
            "git config diff.external /tmp/x",
            "git config set core.sshCommand x",
            "git config set --value x core.sshCommand evil",
            "git config --url https://x core.sshCommand evil",
            "git -c submodule.x.update='!evil' status",
            "git config submodule.x.update '!evil'",
            "git config protocol.ext.allow always",
            "git config --global protocol.allow always",
            "git ls-remote -u 'sh x' origin",
            "git ls-remote -u'sh x' origin",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "git config --get core.pager",
            "git config core.pager",
            "git config --get-all core.sshCommand",
            "git config --list",
            "git config get core.editor",
            "git config user.name t",
            "git ls-remote origin",
            "git config protocol.version 2",
            "git -c protocol.version=2 fetch origin",
        ] {
            assert_ne!(cmd(c), Permission::Deny, "{c}");
        }
    }

    /// Round 15 (Sentinel 2): sed's w, W and s///w write files; protected targets are denied
    /// like tee and dd, unseen targets and the e command ask.
    #[test]
    fn round15_sed_w_writes_are_checked() {
        for c in [
            "sed -n 'w ~/.claude/settings.json' p.json",
            "sed -n 'w ~/.ssh/authorized_keys' k.pub",
            "gsed -n 'W ~/.bashrc' x",
            "sed -n '1,$w .github/workflows/ci.yml' x",
            "sed -n '/a/w ~/.ssh/config' x",
            "sed -e p -e 'w .claude/settings.local.json' x",
            "sed --expression='w ~/.zshrc' x",
            "sed 's/a/b/w ~/.ssh/authorized_keys' x",
            "sed -n 's|a|b|gw .mcp.json' x",
            "sed -n 'p;w ~/.bashrc' x",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        // Round 16: clusters, no blank after w, ';' inside an address or s body, {w file}, busybox.
        for c in [
            "sed -e p -ne 'w ~/.claude/settings.json' x",
            "sed -n 'w~/.claude/settings.json' x",
            "sed -n 'w/home/u/.claude/settings.json' x",
            "sed -n 'w.github/workflows/ci.yml' x",
            "sed -l 1 -n 'w ~/.claude/settings.json' x",
            "sed --line-length 1 -n 'w ~/.claude/settings.json' x",
            "sed -n '/a;b/w ~/.claude/settings.json' x",
            "sed -n 's/[;]/z/w ~/.claude/settings.json' x",
            "sed -n '1{w ~/.claude/settings.json}' x",
            "sed -n '/x/{p;w ~/.ssh/authorized_keys}' x",
            "sed -nEe 'w ~/.bashrc' x",
            "sed -ne'w ~/.bashrc' x",
            "busybox sed -n 'w ~/.bashrc' x",
            "sed -n 'y/a;b/c;d/;w ~/.bashrc' x",
            "sed -n 'a hi;there\nw ~/.bashrc' x",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        // A script file: the guard reads it from the working directory (-nf, -sf, -nEf, -f).
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("scr"), "w ~/.claude/settings.json\n").unwrap();
        for flags in ["-nf", "-sf", "-nEf", "-f", "-n -f", "--file="] {
            let c = if flags == "--file=" {
                "sed --file=scr payload.json".to_string()
            } else {
                format!("sed {flags} scr payload.json")
            };
            let raw = serde_json::json!({"tool_input": {"command": c}}).to_string();
            let r = decide(&raw, Some(d.path()), Tamper::Missing);
            assert_eq!(r.permission, Permission::Deny, "{c}");
        }
        assert_eq!(cmd("sed 'ecmd' f"), Permission::Ask);
        assert_eq!(cmd("busybox sed 's/a/b/e' f"), Permission::Ask);
        for c in [
            "sed -n 'p' x",
            "sed -ne 'p' x",
            "sed -nE 's/(a|b)+/c/g' x",
            "sed -e 's/a/b/;s/c/d/' x",
            "sed '/a;b/d' x",
            "sed -n '/foo/{p;q}' x",
            "sed -l 5 -n p x",
            "sed -n '$!{h;d}' x",
            "sed 's/\\w*/x/g;s/a/w b/' x",
            "sed '1a hello world' x",
            "sed 'y/abc/xyz/' x",
            "busybox sed -n '/a/p' x",
            "sed -i.bak 's/a/b/' src/a.ts",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
        for c in [
            "sed 's/x/touch evil/e' f",
            "sed '1e touch evil' f",
            "sed -n 'w $HOME/.bashrc' x",
            "sed -f /nonexistent/script.sed x",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for c in [
            "sed -n 's/a/b/p' x",
            "sed -n '/wanted/p' x",
            "sed 's/w/W/g' x",
            "sed -n 'w out.txt' x",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    /// Round 17: a label before the w, getopt prefixes of long options, unreadable script
    /// files, and the shared home roots (agents, hooks, cursor rules, XDG_CONFIG_HOME).
    #[test]
    fn round17_sed_labels_abbreviations_and_home_roots() {
        for c in [
            "sed -n ':a;w ~/.bashrc' x",
            "sed -n ':a w ~/.bashrc' x",
            "sed -n ': a;w ~/.bashrc' x",
            "sed -n 'b a;w ~/.bashrc;:a' x",
            "sed -n 'ta;w ~/.bashrc' x",
            "sed -n '/x/b;w ~/.bashrc' x",
            "sed -n '3q;w ~/.bashrc' x",
            "sed -n 'l 5;w ~/.bashrc' x",
            "sed --expr='w ~/.zshrc' x",
            "sed --expre 'w ~/.zshrc' x",
            "sed --exp='w ~/.zshrc' x",
            "sed --in 's/a/b/' .github/workflows/ci.yml",
            "sed --i 's/a/b/' .github/workflows/ci.yml",
            "tee ~/.claude/agents/x.md",
            "tee ~/.claude/hooks/h.sh",
            "tee ~/.cursor/rules/x.mdc",
            "tee ~/.cursor/hooks.json",
            "echo x >> ~/.bash_aliases",
            "tee ~/.xprofile",
            "tee ~/.local/share/systemd/user/x.service",
            "tee ~/.config/systemd/user.control/x.service",
            "tee ~/.config/fish/functions/ls.fish",
            "sed --e='w ~/.zshrc' x",
            "tee ~/.claude/plugins/installed_plugins.json",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in [
            "sed -f /dev/stdin x",
            "sed -nf /proc/self/fd/0 x",
            "sed --file=/dev/stdin x",
            "sed --fil /dev/fd/3 x",
            "sed -f - x",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for c in [
            "sed -n 'p;:a;n;ba' x",
            "sed -n '/x/b end;p;:end' x",
            "sed --quiet 's/a/b/p' x",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
        // With XDG_CONFIG_HOME set, the user services under it are protected like ~/.config's.
        let x = tempfile::tempdir().unwrap();
        let fake_home = tempfile::tempdir().unwrap();
        set_test_dirs(
            Some(fake_home.path().to_path_buf()),
            Some(x.path().to_path_buf()),
            None,
        );
        let c = format!("tee {}/systemd/user/x.service", x.path().display());
        assert_eq!(cmd(&c), Permission::Deny, "{c}");
        let c = format!("tee {}/autostart/x.desktop", x.path().display());
        assert_eq!(cmd(&c), Permission::Deny, "{c}");
        let xd = tempfile::tempdir().unwrap();
        set_test_dirs(
            Some(fake_home.path().to_path_buf()),
            None,
            Some(xd.path().to_path_buf()),
        );
        let c = format!("tee {}/systemd/user/x.service", xd.path().display());
        assert_eq!(cmd(&c), Permission::Deny, "{c}");
        set_test_dirs(None, None, None);
    }

    /// Round 14 item 1: git and gh env, subcommand options and URLs that run a program.
    #[test]
    fn round14_item1_git_forms_that_run_a_program_are_denied() {
        for c in [
            "GIT_EDITOR='gh pr merge 5' git commit --amend",
            "GIT_SEQUENCE_EDITOR='gh pr merge 5' git rebase -i HEAD~2",
            "GIT_PAGER='sh -c x' git log",
            "GIT_PROXY_COMMAND=/tmp/x git fetch",
            "GIT_EXTERNAL_DIFF=/tmp/x git diff",
            "GIT_SSH=/tmp/x git fetch",
            "GIT_SSH_COMMAND='sh x' git fetch",
            "GIT_ASKPASS=/tmp/x git push",
            "GIT_EXEC_PATH=/tmp/x git status",
            "GIT_ALLOW_PROTOCOL=ext git fetch",
            "export GIT_EDITOR=/tmp/x; git commit",
            "env GIT_EDITOR=/tmp/x git commit",
            "bash -c 'GIT_EDITOR=/tmp/x git commit --amend'",
            "EDITOR='sh /tmp/x' git commit",
            "GH_EDITOR='sh /tmp/x' gh pr create",
            "git difftool -y -x 'sh /tmp/x'",
            "git difftool --extcmd='sh /tmp/x'",
            "git difftool --extcmd 'sh /tmp/x'",
            "git difftool -t evil",
            "git mergetool --tool=evil",
            "git -c protocol.ext.allow=always ls-remote 'ext::sh -c x'",
            "git ls-remote 'ext::sh -c touch% /tmp/x'",
            "git fetch 'fd::3'",
            "git remote add zz ext::sh",
            "git -c protocol.allow=always fetch origin",
            "git config protocol.ext.allow always",
            "git rebase -x 'gh pr merge 5' HEAD~2",
            "git rebase --exec='gh pr merge 5' HEAD~2",
            "git ls-remote --upload-pack='sh x' origin",
            "git clone -u 'sh x' https://example.com/r",
            "git grep -O'sh x' foo",
            "git filter-branch --tree-filter 'sh x' HEAD",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        for c in ["git bisect run ./t.sh", "git submodule foreach 'echo hi'"] {
            assert_ne!(cmd(c), Permission::Allow, "{c}");
        }
        // Literals that run nothing, and ordinary git, stay allowed.
        for c in [
            "GIT_PAGER=cat git log",
            "PAGER=cat git log",
            "GIT_EDITOR=true git commit --amend --no-edit",
            "GIT_SEQUENCE_EDITOR=: git rebase -i HEAD~2",
            "git difftool --no-prompt",
            "git diff --stat",
            "git rebase main",
            "git fetch https://example.com/r.git",
            "git remote add up ssh://git@example.com/r.git",
            "git remote add up git@example.com:o/r.git",
            "git add protocol.ts",
            "git diff protocol.rs",
            "git commit -m \"protocol.rs: tidy\"",
            "git log -S \"Decision::deny\"",
            "git log -S 'Decision::deny' --oneline",
            "git log -- a::b",
            "git log --format=\"%h %s\" -- a::b",
            "git show HEAD:src/protocol.rs",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    /// Round 14 item 3: every way to run mikro-orm's migration and schema commands asks.
    #[test]
    fn round14_item3_mikro_orm_runners_ask() {
        for c in [
            "mikro-orm migration:up",
            "mikro-orm-esm migration:fresh",
            "mikro-orm schema:drop --run",
            "npx mikro-orm migration:up",
            "npx mikro-orm-esm schema:update --run",
            "npx @mikro-orm/cli migration:up",
            "npx -p @mikro-orm/cli mikro-orm migration:up",
            "npx --package=@mikro-orm/cli@6 mikro-orm schema:fresh",
            "pnpm exec mikro-orm migration:up",
            "pnpm dlx @mikro-orm/cli migration:up",
            "bunx mikro-orm migration:down",
            "yarn mikro-orm schema:drop",
            "npm exec mikro-orm migration:up",
            "node_modules/.bin/mikro-orm migration:up",
            "./node_modules/.bin/mikro-orm-esm schema:drop --run",
            "bash -c 'npx mikro-orm migration:up'",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for c in ["mikro-orm debug", "npx mikro-orm cache:clear", "npm test"] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }

    #[test]
    fn round13_item4_git_config_code_is_denied() {
        for c in [
            "git -c core.sshCommand='touch /tmp/x' fetch",
            "git -ccore.sshCommand=x fetch",
            "git -c include.path=/tmp/evil status",
            "git -c includeIf.gitdir:/.path=/tmp/evil status",
            "git -c core.pager='sh -c x' log",
            "git -c pager.log='x' log",
            "git -c core.editor=x commit",
            "git -c sequence.editor=x rebase -i HEAD~2",
            "git -c core.gitProxy=x fetch",
            "git -c core.askPass=x fetch",
            "git -c credential.helper='!x' fetch",
            "git -c core.hooksPath=/tmp/h commit",
            "git -c core.fsmonitor=x status",
            "git -c diff.external=x diff",
            "git -c merge.x.driver=x merge b",
            "git -c alias.st='!x' st",
            "git --config-env=core.sshCommand=EVIL fetch",
            "git --config-env core.pager=EVIL log",
            "git --exec-path=/tmp/x status",
            "git init --template=/tmp/t",
            "git clone --template /tmp/t https://example.com/r",
            "git -c init.templateDir=/tmp/t init",
            "git -c protocol.ext.allow=always status",
        ] {
            let p = cmd(c);
            assert!(
                p == Permission::Deny || c.contains("protocol.ext"),
                "{c}: {p:?}"
            );
        }
        for c in [
            "git -c user.name=t commit -m x",
            "git -C sub status",
            "git -c color.ui=never log",
            "git init",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
        for c in [
            "XDG_CONFIG_HOME=/tmp/x git status",
            "env XDG_CONFIG_HOME=/tmp/x git status",
            "export XDG_CONFIG_HOME=/tmp/x; git status",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        assert_eq!(cmd("GIT_SSH_COMMAND='sh -c x' git fetch"), Permission::Deny);
        assert_ne!(
            cmd("GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.pager GIT_CONFIG_VALUE_0=x git log"),
            Permission::Allow
        );
        assert_ne!(
            cmd("GIT_CONFIG_GLOBAL=/tmp/g git status"),
            Permission::Allow
        );
        assert_eq!(cmd("XDG_CONFIG_HOME=/tmp/x ls"), Permission::Allow);
    }

    /// Round 13 item 5: ssh, npm and codex config, and linger.
    #[test]
    fn round13_item5_more_protected_writes() {
        for c in [
            "echo x >> ~/.ssh/config",
            "cp k ~/.ssh/authorized_keys",
            "echo x > ~/.npmrc",
            "echo x > .npmrc",
            "echo x > packages/a/.npmrc",
            "echo x > .codex/config.toml",
        ] {
            assert_eq!(cmd(c), Permission::Deny, "{c}");
        }
        assert_eq!(file(&home_file(".ssh/config")), Permission::Deny);
        assert_eq!(file(&home_file(".npmrc")), Permission::Deny);
        assert_eq!(file(".codex/config.toml"), Permission::Deny);
        assert_eq!(cmd("loginctl enable-linger me"), Permission::Ask);
        assert_eq!(cmd("loginctl list-sessions"), Permission::Allow);
    }

    /// Round 13 item 6: more data-wiping tools, and SQL from a variable.
    #[test]
    fn round13_item6_more_wipes_ask() {
        for c in [
            "mongosh --eval 'db.users.drop()'",
            "mongosh \"$URL\" --eval 'db.dropDatabase()'",
            "redis-cli FLUSHALL",
            "redis-cli -h x flushdb",
            "mikro-orm migration:up",
            "mikro-orm schema:drop --run",
            "dotnet ef database update",
            "dotnet ef database drop -f",
            "npm run db:reset",
            "pnpm run db:push",
            "bun run migrate",
            "yarn db:seed",
            "pnpm migrate:up",
            "psql -c \"$SQL\"",
            "psql -c $SQL",
            "psql \"$DATABASE_URL\" -c \"$Q\"",
        ] {
            assert_eq!(cmd(c), Permission::Ask, "{c}");
        }
        for c in [
            "mongosh --eval 'db.users.find()'",
            "redis-cli GET a",
            "dotnet ef migrations list",
            "npm run build",
            "npm install migrate-mongo",
            "pnpm test",
            "psql -c 'SELECT 1'",
        ] {
            assert_eq!(cmd(c), Permission::Allow, "{c}");
        }
    }
}
