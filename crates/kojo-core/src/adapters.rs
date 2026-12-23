//! The 6 pluggable adapter slots.
//!
//! Core logic never branches on a vendor. Everything Kojo knows about a specific tool is
//! plain data in [`CATALOG`] (names, config files, CI paths, merge commands to block).
//! Any tool not listed plugs in through `kind: "custom"` with a `command` (JSON on stdin,
//! JSON on stdout) or an HTTPS `webhook` speaking the same contract.

use crate::protocol::{BranchLease, PrSnapshot, WorkItem, WorkState};
use crate::report::{closest, Diag, Level};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One of the six adapter slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    Runtime,
    Vcs,
    Tracker,
    Preview,
    Queue,
    Signals,
    Environment,
}

impl Slot {
    pub const ALL: [Slot; 7] = [
        Slot::Runtime,
        Slot::Vcs,
        Slot::Tracker,
        Slot::Preview,
        Slot::Queue,
        Slot::Signals,
        Slot::Environment,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Slot::Runtime => "runtime",
            Slot::Vcs => "vcs",
            Slot::Tracker => "tracker",
            Slot::Preview => "preview",
            Slot::Queue => "queue",
            Slot::Signals => "signals",
            Slot::Environment => "environment",
        }
    }
    pub fn parse(s: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|x| x.name() == s)
    }
    /// What the slot does, in one line.
    pub fn purpose(self) -> &'static str {
        match self {
            Slot::Runtime => "runs station agents (writes, reviews, proves)",
            Slot::Vcs => "hosts branches and pull requests",
            Slot::Tracker => "holds work items and handoff posts",
            Slot::Preview => "gives a URL per PR or SHA for blind proof",
            Slot::Queue => "durable events, branch leases, WIP caps, stop switch",
            Slot::Signals => "read-only production signals for proactive cards",
            Slot::Environment => "gives each repo a sandbox and cleans it up after every run",
        }
    }
    /// Zero-infra default used when a config does not name an adapter.
    pub fn default_kind(self) -> &'static str {
        match self {
            Slot::Runtime => "manual",
            Slot::Vcs => "git",
            Slot::Tracker => "none",
            Slot::Preview => "none",
            Slot::Queue => "local",
            Slot::Signals => "none",
            Slot::Environment => "none",
        }
    }
}

/// Catalog data for one adapter. Data only: no behavior.
#[derive(Debug, Clone, Copy)]
pub struct AdapterSpec {
    pub slot: Slot,
    pub kind: &'static str,
    pub label: &'static str,
    /// Repo files that suggest this adapter (detection and tier-0 infra rules).
    pub config_files: &'static [&'static str],
    /// CI definition paths this host runs (protected by the guard).
    pub ci_paths: &'static [&'static str],
    /// Regex fragments for CLI merge or auto-merge commands the guard blocks.
    pub merge_cli: &'static [&'static str],
    /// Remote URL host fragments that identify this VCS host.
    pub remote_hosts: &'static [&'static str],
    /// Executables or repo paths that show this runtime is installed.
    pub detect_bins: &'static [&'static str],
    pub detect_paths: &'static [&'static str],
    /// Default skills folder for a runtime (installer).
    pub skills_target: Option<&'static str>,
    /// Needs a command or webhook (custom escape hatch).
    pub needs_endpoint: bool,
}

impl AdapterSpec {
    const fn new(slot: Slot, kind: &'static str, label: &'static str) -> Self {
        Self {
            slot,
            kind,
            label,
            config_files: &[],
            ci_paths: &[],
            merge_cli: &[],
            remote_hosts: &[],
            detect_bins: &[],
            detect_paths: &[],
            skills_target: None,
            needs_endpoint: false,
        }
    }
}

macro_rules! spec {
    ($slot:ident, $kind:expr, $label:expr $(, $f:ident : $v:expr)* $(,)?) => {
        AdapterSpec { $($f: $v,)* ..AdapterSpec::new(Slot::$slot, $kind, $label) }
    };
}

/// Every adapter Kojo knows by name. Add a row to support a tool; Core code never changes.
pub const CATALOG: &[AdapterSpec] = &[
    // runtime
    spec!(Runtime, "claude-code", "Claude Code", detect_bins: &["claude"], detect_paths: &[".claude", "CLAUDE.md"], skills_target: Some("~/.claude/skills")),
    spec!(Runtime, "codex", "Codex", detect_bins: &["codex"], detect_paths: &[".codex"], skills_target: Some("~/.codex/skills")),
    spec!(Runtime, "cursor", "Cursor", detect_bins: &["cursor-agent", "cursor"], detect_paths: &[".cursor", ".cursorrules"], skills_target: Some("~/.cursor/skills")),
    spec!(Runtime, "grok", "Grok", detect_bins: &["grok"], detect_paths: &[".grok"], skills_target: Some("~/.agents/skills")),
    spec!(Runtime, "pi", "Pi", detect_bins: &["pi"], detect_paths: &[".pi"], skills_target: Some("~/.pi/agent/skills")),
    spec!(Runtime, "opencode", "OpenCode", detect_bins: &["opencode"], detect_paths: &[".opencode", "opencode.json"], skills_target: Some("~/.config/opencode/skills")),
    spec!(Runtime, "cmux", "cmux (one acpmux session per station run: kojo cmux-runtime)", detect_bins: &["cmux"]),
    spec!(Runtime, "manual", "Manual (a human runs each station)"),
    spec!(Runtime, "custom", "Custom runner (command or webhook)", needs_endpoint: true),
    // vcs
    spec!(Vcs, "github", "GitHub", ci_paths: &[".github/workflows/"], remote_hosts: &["github.com"],
        merge_cli: &[r"gh +pr +merge( |$)", r"gh +api( +[^ ]+)* +[^ ]*/(auto-)?merge([ ?#/]|$)", r"gh +api .*(mergePullRequest|enablePullRequestAutoMerge)"]),
    spec!(Vcs, "gitlab", "GitLab", ci_paths: &[".gitlab-ci.yml", ".gitlab/"], remote_hosts: &["gitlab"],
        merge_cli: &[r"glab +mr +(merge|accept)( |$)", r#"glab +api .*(merge([ ?#/&='"]|$)|merge_when|auto_merge)"#]),
    spec!(Vcs, "bitbucket", "Bitbucket", ci_paths: &["bitbucket-pipelines.yml"], remote_hosts: &["bitbucket.org"]),
    spec!(Vcs, "forgejo", "Forgejo", ci_paths: &[".forgejo/workflows/"], remote_hosts: &["codeberg.org"], merge_cli: &[r"(tea|fj) +(pr|pulls) +(merge|m)( |$)"]),
    spec!(Vcs, "gitea", "Gitea", ci_paths: &[".gitea/workflows/"], merge_cli: &[r"tea +pulls +(merge|m)( |$)"]),
    spec!(Vcs, "git", "Plain git (local branches, no hosted PRs)"),
    spec!(Vcs, "custom", "Custom VCS host", needs_endpoint: true),
    // tracker
    spec!(Tracker, "linear", "Linear"),
    spec!(Tracker, "github-issues", "GitHub Issues"),
    spec!(Tracker, "gitlab-issues", "GitLab Issues"),
    spec!(Tracker, "jira", "Jira"),
    spec!(Tracker, "shortcut", "Shortcut"),
    spec!(Tracker, "plane", "Plane"),
    spec!(Tracker, "none", "None (PR-only)"),
    spec!(Tracker, "custom", "Custom tracker", needs_endpoint: true),
    // preview
    spec!(Preview, "vercel", "Vercel", config_files: &["vercel.json"]),
    spec!(Preview, "netlify", "Netlify", config_files: &["netlify.toml"]),
    spec!(Preview, "cloudflare", "Cloudflare", config_files: &["wrangler.toml", "wrangler.jsonc"]),
    spec!(Preview, "fly", "Fly", config_files: &["fly.toml"]),
    spec!(Preview, "render", "Render", config_files: &["render.yaml"]),
    spec!(Preview, "docker", "Docker (local container)", config_files: &["docker-compose.yml", "compose.yaml"]),
    spec!(Preview, "local-playwright", "Local browser run"),
    spec!(
        Preview,
        "url-template",
        "Any URL template (preview.urlPattern)"
    ),
    spec!(Preview, "none", "None"),
    spec!(Preview, "custom", "Custom preview", needs_endpoint: true),
    // queue
    spec!(Queue, "local", "Local files (zero infra)"),
    spec!(Queue, "upstash", "Upstash QStash + Redis"),
    spec!(Queue, "redis", "Redis"),
    spec!(Queue, "postgres", "Postgres"),
    spec!(Queue, "sqs", "SQS"),
    spec!(Queue, "temporal", "Temporal"),
    spec!(Queue, "custom", "Custom queue", needs_endpoint: true),
    // signals
    spec!(Signals, "posthog", "PostHog"),
    spec!(Signals, "datadog", "Datadog"),
    spec!(Signals, "sentry", "Sentry"),
    spec!(Signals, "grafana", "Grafana"),
    spec!(Signals, "slack", "Slack (read-only)"),
    spec!(Signals, "teams", "Teams (read-only)"),
    spec!(Signals, "webhook", "Generic webhook", needs_endpoint: true),
    spec!(Signals, "none", "None"),
    spec!(Signals, "custom", "Custom signals", needs_endpoint: true),
    // environment
    spec!(Environment, "none", "None"),
    spec!(Environment, "custom", "Custom sandbox provider (command or webhook)", needs_endpoint: true),
];

/// Where agent tools look for repo instruction files: what `kojo context compile` discovers.
/// Add a row to support a tool; Core code never changes.
pub const CONTEXT_FILES: &[&str] = &[
    "**/AGENTS.md",
    "**/AGENTS.override.md",
    "**/CLAUDE.md",
    "**/.claude/rules/**/*.md",
    "**/.cursorrules",
    "**/.cursor/rules/**/*.mdc",
    "**/.devin/rules/**/*.md",
    "**/.windsurf/rules/**/*.md",
    "**/.github/copilot-instructions.md",
    "**/.github/instructions/**/*.instructions.md",
];

/// Catalog rows for one slot.
/// Round 27 (N90): the variable each runtime sets for its hooks naming the project folder the
/// session serves. Vendor names live here, in the adapter table, not in the guard.
const HOOK_PROJECT_ENV: &[(&str, &str)] = &[("claude-code", "CLAUDE_PROJECT_DIR")];

/// The project folder the agent runtime says this hook serves, when it says one (an absolute
/// folder that exists). Runtimes that set none get `--root` in their hook command instead.
pub fn hook_project_dir() -> Option<PathBuf> {
    hook_project_dir_from(&|k| std::env::var(k).ok())
}

pub fn hook_project_dir_from(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    HOOK_PROJECT_ENV
        .iter()
        .filter_map(|(_, k)| var(k))
        .map(PathBuf::from)
        .find(|p| p.is_absolute() && p.is_dir())
}

pub fn catalog(slot: Slot) -> impl Iterator<Item = &'static AdapterSpec> {
    CATALOG.iter().filter(move |s| s.slot == slot)
}

/// Kind names for one slot.
pub fn kinds(slot: Slot) -> Vec<&'static str> {
    catalog(slot).map(|s| s.kind).collect()
}

/// Catalog row for a slot and kind.
pub fn find(slot: Slot, kind: &str) -> Option<&'static AdapterSpec> {
    catalog(slot).find(|s| s.kind == kind)
}

/// CI definition paths of every known VCS host (the guard protects them all).
pub fn all_ci_paths() -> Vec<&'static str> {
    CATALOG
        .iter()
        .flat_map(|s| s.ci_paths.iter().copied())
        .collect()
}

/// Merge command fragments of every known VCS host (the guard blocks them all).
pub fn all_merge_cli() -> Vec<&'static str> {
    CATALOG
        .iter()
        .flat_map(|s| s.merge_cli.iter().copied())
        .collect()
}

/// Host config files of every known preview host (infra for the tier-0 rule).
pub fn all_host_config_files() -> Vec<&'static str> {
    CATALOG
        .iter()
        .filter(|s| s.slot == Slot::Preview && s.kind != "docker")
        .flat_map(|s| s.config_files.iter().copied())
        .collect()
}

/// One configured adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterRef {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_vars: Vec<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub options: Map<String, Value>,
}

impl AdapterRef {
    pub fn kind(kind: &str) -> Self {
        Self {
            kind: kind.into(),
            command: None,
            webhook: None,
            env_vars: vec![],
            options: Map::new(),
        }
    }
}

/// The seven slots as configured (or derived for 1.x files).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdaptersConfig {
    pub runtime: AdapterRef,
    pub vcs: AdapterRef,
    pub tracker: AdapterRef,
    pub preview: AdapterRef,
    pub queue: AdapterRef,
    pub signals: AdapterRef,
    pub environment: AdapterRef,
}

impl Default for AdaptersConfig {
    fn default() -> Self {
        Self {
            runtime: AdapterRef::kind(Slot::Runtime.default_kind()),
            vcs: AdapterRef::kind(Slot::Vcs.default_kind()),
            tracker: AdapterRef::kind(Slot::Tracker.default_kind()),
            preview: AdapterRef::kind(Slot::Preview.default_kind()),
            queue: AdapterRef::kind(Slot::Queue.default_kind()),
            signals: AdapterRef::kind(Slot::Signals.default_kind()),
            environment: AdapterRef::kind(Slot::Environment.default_kind()),
        }
    }
}

impl AdaptersConfig {
    pub fn get(&self, slot: Slot) -> &AdapterRef {
        match slot {
            Slot::Runtime => &self.runtime,
            Slot::Vcs => &self.vcs,
            Slot::Tracker => &self.tracker,
            Slot::Preview => &self.preview,
            Slot::Queue => &self.queue,
            Slot::Signals => &self.signals,
            Slot::Environment => &self.environment,
        }
    }
    pub fn get_mut(&mut self, slot: Slot) -> &mut AdapterRef {
        match slot {
            Slot::Runtime => &mut self.runtime,
            Slot::Vcs => &mut self.vcs,
            Slot::Tracker => &mut self.tracker,
            Slot::Preview => &mut self.preview,
            Slot::Queue => &mut self.queue,
            Slot::Signals => &mut self.signals,
            Slot::Environment => &mut self.environment,
        }
    }

    /// Adapters from a config value: `adapters` when present, else derived from 1.x fields.
    pub fn from_config(cfg: &Value) -> (Self, Vec<Slot>) {
        let mut out = Self::default();
        let mut derived = Vec::new();
        let given = cfg.get("adapters").and_then(Value::as_object);
        for slot in Slot::ALL {
            match given
                .and_then(|g| g.get(slot.name()))
                .and_then(|v| serde_json::from_value::<AdapterRef>(v.clone()).ok())
            {
                Some(a) => *out.get_mut(slot) = a,
                None => {
                    derived.push(slot);
                    if slot == Slot::Preview {
                        if let Some(p) = cfg.pointer("/preview/provider").and_then(Value::as_str) {
                            out.preview = AdapterRef::kind(p);
                        }
                    }
                }
            }
        }
        (out, derived)
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// Cross-field checks for the `adapters` block.
pub fn check(cfg: &Value) -> Vec<Diag> {
    let mut errs = Vec::new();
    let version = cfg
        .get("schemaVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(ad) = cfg.get("adapters").and_then(Value::as_object) else {
        return errs;
    };
    if version != "2.0.0" {
        errs.push(Diag::error(
            "$.adapters",
            format!("adapters needs schemaVersion 2.0.0 (file says {version})"),
            "set schemaVersion to \"2.0.0\", or remove adapters to stay on 1.x",
        ));
    }
    for (name, v) in ad {
        let Some(slot) = Slot::parse(name) else {
            continue;
        };
        let path = format!("$.adapters.{name}");
        let kind = v.get("kind").and_then(Value::as_str).unwrap_or("");
        let names = kinds(slot);
        match find(slot, kind) {
            None => {
                let hint = closest(kind, names.iter().copied())
                    .map(|c| format!(" (closest: \"{c}\")"))
                    .unwrap_or_default();
                errs.push(Diag::error(
                    format!("{path}.kind"),
                    format!("\"{kind}\" is not a known {name} adapter"),
                    format!("set {path}.kind to one of {}{hint}, or use \"custom\" with a command or webhook", names.join(", ")),
                ));
            }
            Some(spec) if spec.needs_endpoint => {
                let has = |k: &str| {
                    v.get(k)
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                };
                if !has("command") && !has("webhook") {
                    errs.push(Diag::error(
                        &path,
                        format!("{kind} adapter has no command or webhook"),
                        format!("add {path}.command (JSON on stdin, JSON on stdout) or {path}.webhook (https URL)"),
                    ));
                }
            }
            Some(_) => {}
        }
        if slot == Slot::Preview
            && kind == "url-template"
            && cfg
                .pointer("/preview/urlPattern")
                .and_then(Value::as_str)
                .is_none()
        {
            errs.push(Diag::error(
                &path,
                "url-template preview needs preview.urlPattern",
                "set preview.urlPattern, for example https://pr-{pr}.preview.example.com",
            ));
        }
        if slot == Slot::Preview {
            if let Some(p) = cfg.pointer("/preview/provider").and_then(Value::as_str) {
                if p != kind && p != "none" && p != "custom" {
                    errs.push(Diag {
                        level: Level::Warn,
                        path: "$.preview.provider".into(),
                        msg: format!("preview.provider \"{p}\" differs from adapters.preview.kind \"{kind}\""),
                        fix: format!("set preview.provider to \"{kind}\" (adapters.preview wins)"),
                    });
                }
            }
        }
    }
    errs
}

/// Adapter call failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterError(pub String);

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AdapterError {}

pub type AdapterResult<T> = Result<T, AdapterError>;

/// A job for one station run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StationJob {
    pub station: String,
    pub work_item_id: String,
    #[serde(default)]
    pub sha: Option<String>,
    /// Fresh context required (review and proof stations).
    pub fresh_context: bool,
}

/// One read-only signal from production.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub source: String,
    pub title: String,
    pub link: String,
}

/// runtime: runs a station agent. Returns an opaque run id.
pub trait Runtime {
    fn dispatch(&self, job: &StationJob) -> AdapterResult<String>;
}

/// vcs: branches and PRs. There is deliberately no merge method: a human merges.
pub trait Vcs {
    fn open_pr(&self, branch: &str, base: &str, title: &str, body: &str) -> AdapterResult<String>;
    fn snapshot(&self, pr_ref: &str) -> AdapterResult<PrSnapshot>;
    fn comment(&self, pr_ref: &str, body: &str) -> AdapterResult<()>;
}

/// tracker: work items and handoff posts.
pub trait Tracker {
    fn get(&self, id: &str) -> AdapterResult<WorkItem>;
    fn post(&self, id: &str, body: &str) -> AdapterResult<()>;
    fn set_state(&self, id: &str, state: WorkState) -> AdapterResult<()>;
}

/// preview: a URL per PR or SHA, or None when not deployed yet.
pub trait Preview {
    fn url_for(&self, pr_ref: &str, sha: &str) -> AdapterResult<Option<String>>;
}

/// queue: durable events, branch leases and the global stop switch.
pub trait Queue {
    fn publish(&self, topic: &str, payload: &Value) -> AdapterResult<()>;
    fn acquire_lease(&self, lease: &BranchLease, now: i64) -> AdapterResult<bool>;
    fn release_lease(&self, branch: &str, holder: &str) -> AdapterResult<()>;
    fn stopped(&self) -> AdapterResult<bool>;
}

/// signals: read-only production signals.
pub trait Signals {
    fn poll(&self, since_unix: i64) -> AdapterResult<Vec<Signal>>;
}

/// Zero-infra queue on the local disk: JSONL topics, lease files, a STOP file.
pub struct LocalQueue {
    dir: PathBuf,
}

impl LocalQueue {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
    fn lease_path(&self, branch: &str) -> PathBuf {
        let safe: String = branch
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        // The readable part is lossy ("a/b" and "a_b" match), so a hash of the real name keeps
        // distinct branches on distinct leases. The TypeScript queue uses the same name.
        let digest = crate::gates::sha256_hex(branch.as_bytes());
        self.dir
            .join("leases")
            .join(format!("{safe}-{}.json", &digest[..12]))
    }
    /// The lease name used before the hash suffix. Still read so an old lease is never ignored.
    fn legacy_lease_path(&self, branch: &str) -> PathBuf {
        let safe: String = branch
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.dir.join("leases").join(format!("{safe}.json"))
    }
}

/// A per-branch lock file held for one read-modify-write of a lease. Created with
/// create_new (atomic on every local filesystem) and holding a random token. Unlock removes the
/// file only while the token is still ours, so a lock that was broken as stale and retaken is
/// never deleted by its old holder. A lock older than LOCK_STALE_SECS is from a crashed holder;
/// it is broken only while holding a short-lived `<lock>.breaker` mutex (also create_new), and
/// only if its inode and mtime still match what was seen as stale. The TypeScript queue uses the
/// same paths and the same protocol.
struct LeaseLock {
    path: PathBuf,
    token: String,
}

const LOCK_STALE_SECS: u64 = 30;
const LOCK_WAIT_MS: u64 = 5_000;

fn random_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    let a = h.finish();
    let b = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    format!("{a:016x}{b:016x}")
}

/// Identity of a lock file at one moment: inode (unix) and mtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    ino: u64,
    mtime: std::time::SystemTime,
}

fn stamp(p: &Path) -> Option<Stamp> {
    let m = fs::metadata(p).ok()?;
    #[cfg(unix)]
    let ino = std::os::unix::fs::MetadataExt::ino(&m);
    #[cfg(not(unix))]
    let ino = 0;
    Some(Stamp {
        ino,
        mtime: m.modified().ok()?,
    })
}

fn older_than(s: &Stamp, secs: u64) -> bool {
    s.mtime
        .elapsed()
        .ok()
        .is_some_and(|age| age.as_secs() > secs)
}

/// Create `p` exclusively with a fresh token inside. Err(AlreadyExists) when it is taken.
fn create_token_file(p: &Path) -> std::io::Result<String> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)?;
    let token = random_token();
    let _ = writeln!(f, "{token}");
    Ok(token)
}

/// Remove `p` only when it still holds `token`.
fn remove_if_token(p: &Path, token: &str) {
    if fs::read_to_string(p).is_ok_and(|s| s.trim() == token) {
        let _ = fs::remove_file(p);
    }
}

/// "<inode>-<mtime ns>": names one instance of a file, so a successor never shares its name.
fn stamp_id(s: &Stamp) -> String {
    let ns = s
        .mtime
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{ns}", s.ino)
}

fn suffixed(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// The breaker for one exact stale lock: "<lock>.breaker.<ino>-<mtime ns>". It is never shared
/// with a later lock, so it is never deleted by path while it guards a live lock.
fn breaker_path(lock: &Path, seen: &Stamp) -> PathBuf {
    suffixed(lock, &format!(".breaker.{}", stamp_id(seen)))
}

const BREAKER_CHAIN: usize = 64;

/// Break the stale lock `seen` while holding its own breaker. Never removes a lock that is not
/// the exact file seen as stale, and never removes a breaker that another process may hold: a
/// crashed (stale) breaker is passed by taking "<breaker>.next.<n>", n = 1, 2, ..., up to
/// BREAKER_CHAIN links. A link is never deleted by path to get past it; past the cap the call
/// fails closed with an error. Ok(true) when the caller should retry, Ok(false) when it should
/// back off (a live breaker, or a lock that could not be removed).
/// Tests widen the check-then-remove window to make races visible. A no-op in real builds.
#[cfg(test)]
fn race_pause() {
    if std::env::var_os("KOJO_RACE_PAUSE").is_some() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
#[cfg(not(test))]
fn race_pause() {}

fn break_stale(lock: &Path, seen: Stamp) -> AdapterResult<bool> {
    let mut chain = vec![breaker_path(lock, &seen)];
    loop {
        let b = chain.last().cloned().unwrap_or_default();
        match create_token_file(&b) {
            Ok(token) => {
                let mut gone = true;
                if stamp(lock) == Some(seen) {
                    race_pause();
                    gone = match fs::remove_file(lock) {
                        Ok(()) => true,
                        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                    };
                }
                if gone {
                    // This lock instance is gone, so no one can need its older links again.
                    // They are named for it alone and are removed only after the lock is.
                    for older in &chain[..chain.len() - 1] {
                        let _ = fs::remove_file(older);
                    }
                }
                remove_if_token(&b, &token);
                // False when the lock could not be removed (a directory, say): back off.
                return Ok(gone);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if stamp(lock) != Some(seen) {
                    return Ok(true); // already broken or replaced
                }
                match stamp(&b) {
                    Some(bs) if older_than(&bs, LOCK_STALE_SECS) => {
                        // A link is never deleted by path to get past it: the chain only grows,
                        // and exactly one process can create the newest link.
                        if chain.len() >= BREAKER_CHAIN {
                            return Err(AdapterError(format!(
                                "lease lock {} has {} stale breaker links and is failing closed. First confirm no kojo process is running, then the owner clears it by deleting the files named {}.breaker.* next to the lock (and the lock itself if it is a dead holder's).",
                                lock.display(),
                                BREAKER_CHAIN,
                                lock.display()
                            )));
                        }
                        chain.push(suffixed(&chain[0], &format!(".next.{}", chain.len())));
                    }
                    Some(_) => return Ok(false), // a live breaker is at work
                    None => return Ok(true),     // released between create and stat
                }
            }
            Err(_) => return Ok(false),
        }
    }
}

impl LeaseLock {
    fn take(lease: &Path) -> AdapterResult<Self> {
        Self::take_within(lease, LOCK_WAIT_MS)
    }
    /// Wait up to `wait_ms` with backoff (2 ms doubling to 50 ms), also while a breaker is busy.
    fn take_within(lease: &Path, wait_ms: u64) -> AdapterResult<Self> {
        let p = lease.with_extension("json.lock");
        let start = std::time::Instant::now();
        let mut pause = 2u64;
        loop {
            match create_token_file(&p) {
                Ok(token) => return Ok(Self { path: p, token }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    match stamp(&p) {
                        // Released between create and stat, or a path that cannot be read (a
                        // dangling link): retry, but never past the deadline.
                        None if start.elapsed().as_millis() as u64 >= wait_ms => {
                            return Err(AdapterError(format!(
                                "lease lock {} exists but cannot be read",
                                p.display()
                            )));
                        }
                        None => {
                            std::thread::sleep(std::time::Duration::from_millis(pause));
                            pause = (pause * 2).min(50);
                            continue;
                        }
                        Some(s) if older_than(&s, LOCK_STALE_SECS) => {
                            if break_stale(&p, s)? {
                                if start.elapsed().as_millis() as u64 >= wait_ms {
                                    return Err(AdapterError(format!(
                                        "lease lock {} is busy",
                                        p.display()
                                    )));
                                }
                                continue;
                            }
                        }
                        Some(_) => {}
                    }
                    if start.elapsed().as_millis() as u64 >= wait_ms {
                        return Err(AdapterError(format!("lease lock {} is busy", p.display())));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(pause));
                    pause = (pause * 2).min(50);
                }
                Err(e) => return Err(io(e)),
            }
        }
    }
}

impl Drop for LeaseLock {
    fn drop(&mut self) {
        remove_if_token(&self.path, &self.token);
    }
}

fn io(e: std::io::Error) -> AdapterError {
    AdapterError(e.to_string())
}

impl Queue for LocalQueue {
    fn publish(&self, topic: &str, payload: &Value) -> AdapterResult<()> {
        if !topic
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
        {
            return Err(AdapterError(format!("bad topic name {topic}")));
        }
        let d = self.dir.join("topics");
        fs::create_dir_all(&d).map_err(io)?;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.join(format!("{topic}.jsonl")))
            .map_err(io)?;
        writeln!(f, "{payload}").map_err(io)
    }
    /// Takeover is atomic: under a per-branch lock file, read the lease, write a temp file,
    /// rename it over the lease, then re-read and confirm this holder won.
    fn acquire_lease(&self, lease: &BranchLease, now: i64) -> AdapterResult<bool> {
        let p = self.lease_path(&lease.branch);
        fs::create_dir_all(p.parent().unwrap_or(Path::new("."))).map_err(io)?;
        let body = serde_json::to_string(lease).map_err(|e| AdapterError(e.to_string()))?;
        let _lock = LeaseLock::take(&p)?;
        let cur: Option<Option<BranchLease>> = match fs::read_to_string(&p) {
            Ok(s) => Some(serde_json::from_str(&s).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io(e)),
        };
        match cur {
            None => {}
            Some(Some(c)) if c.holder == lease.holder || c.is_expired(now) => {}
            Some(Some(_)) => return Ok(false),
            Some(None) => {
                return Err(AdapterError(format!(
                    "unreadable lease file {}",
                    p.display()
                )))
            }
        }
        // A lease written under the old (unhashed) name still counts until it expires.
        let legacy = self.legacy_lease_path(&lease.branch);
        match fs::read_to_string(&legacy) {
            Ok(s) => match serde_json::from_str::<BranchLease>(&s) {
                Ok(c) if c.branch != lease.branch => {}
                Ok(c) if c.holder == lease.holder || c.is_expired(now) => {
                    let _ = fs::remove_file(&legacy);
                }
                Ok(_) => return Ok(false),
                Err(_) => {
                    return Err(AdapterError(format!(
                        "unreadable lease file {}",
                        legacy.display()
                    )))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(e)),
        }
        let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&tmp, &body).map_err(io)?;
        fs::rename(&tmp, &p).map_err(io)?;
        let after: Option<BranchLease> = fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        Ok(after.is_some_and(|a| a.holder == lease.holder))
    }
    fn release_lease(&self, branch: &str, holder: &str) -> AdapterResult<()> {
        let p = self.lease_path(branch);
        let legacy = self.legacy_lease_path(branch);
        if !p.exists() && !legacy.exists() {
            return Ok(());
        }
        fs::create_dir_all(p.parent().unwrap_or(Path::new("."))).map_err(io)?;
        let _lock = LeaseLock::take(&p)?;
        let old: Option<BranchLease> = fs::read_to_string(&legacy)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        if let Some(c) = old.filter(|c| c.branch == branch) {
            if c.holder != holder {
                return Err(AdapterError(format!(
                    "lease on {branch} is held by {}",
                    c.holder
                )));
            }
            fs::remove_file(&legacy).map_err(io)?;
        }
        let cur: Option<BranchLease> = fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        match cur {
            Some(c) if c.holder == holder => fs::remove_file(p).map_err(io),
            Some(c) => Err(AdapterError(format!(
                "lease on {branch} is held by {}",
                c.holder
            ))),
            None => Ok(()),
        }
    }
    fn stopped(&self) -> AdapterResult<bool> {
        Ok(self.dir.join("STOP").exists())
    }
}

/// The escape hatch: any tool behind a command that reads one JSON request on stdin and
/// writes one JSON reply on stdout: `{"slot","op","payload"}` in, `{"ok":true,"result":...}` out.
pub struct CommandAdapter {
    pub slot: Slot,
    pub command: String,
}

impl CommandAdapter {
    pub fn call(&self, op: &str, payload: Value) -> AdapterResult<Value> {
        let req = json!({"slot": self.slot.name(), "op": op, "payload": payload});
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(&self.command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io)?;
        if let Some(mut si) = child.stdin.take() {
            si.write_all(req.to_string().as_bytes()).map_err(io)?;
        }
        let out = child.wait_with_output().map_err(io)?;
        if !out.status.success() {
            return Err(AdapterError(format!(
                "adapter command exited {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        let v: Value = serde_json::from_slice(&out.stdout)
            .map_err(|e| AdapterError(format!("adapter reply is not JSON: {e}")))?;
        if v.get("ok") != Some(&Value::Bool(true)) {
            return Err(AdapterError(format!("adapter said not ok: {v}")));
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }
}

impl Runtime for CommandAdapter {
    fn dispatch(&self, job: &StationJob) -> AdapterResult<String> {
        let r = self.call(
            "dispatch",
            serde_json::to_value(job).map_err(|e| AdapterError(e.to_string()))?,
        )?;
        r.as_str()
            .map(String::from)
            .ok_or_else(|| AdapterError("dispatch result must be a run id string".into()))
    }
}

impl Preview for CommandAdapter {
    fn url_for(&self, pr_ref: &str, sha: &str) -> AdapterResult<Option<String>> {
        let r = self.call("url_for", json!({"pr": pr_ref, "sha": sha}))?;
        Ok(r.as_str().map(String::from))
    }
}

/// Preview from `preview.urlPattern` with `{pr}` and `{sha}` placeholders.
pub struct UrlTemplatePreview {
    pub pattern: String,
}

impl Preview for UrlTemplatePreview {
    fn url_for(&self, pr_ref: &str, sha: &str) -> AdapterResult<Option<String>> {
        Ok(Some(
            self.pattern.replace("{pr}", pr_ref).replace("{sha}", sha),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_has_custom_or_endpoint_escape_hatch() {
        for slot in Slot::ALL {
            assert!(
                catalog(slot).any(|s| s.needs_endpoint),
                "{slot:?} has no escape hatch"
            );
            assert!(
                find(slot, slot.default_kind()).is_some(),
                "{slot:?} default missing"
            );
        }
    }

    #[test]
    fn check_flags_unknown_and_endpointless() {
        let cfg = json!({"schemaVersion":"2.0.0","adapters":{"tracker":{"kind":"jria"},"runtime":{"kind":"custom"}}});
        let errs = check(&cfg);
        assert!(errs.iter().any(|e| e.fix.contains("\"jira\"")), "{errs:?}");
        assert!(errs.iter().any(|e| e.msg.contains("no command or webhook")));
        let old = json!({"schemaVersion":"1.1.0","adapters":{}});
        assert!(check(&old).iter().any(|e| e.msg.contains("2.0.0")));
    }

    #[test]
    fn derives_from_legacy() {
        let (a, derived) = AdaptersConfig::from_config(&json!({"preview":{"provider":"netlify"}}));
        assert_eq!(a.preview.kind, "netlify");
        assert_eq!(derived.len(), Slot::ALL.len());
    }

    #[test]
    fn local_queue_expired_takeover_has_one_winner() {
        let d = tempfile::tempdir().unwrap();
        let q = LocalQueue::new(d.path());
        let old = BranchLease {
            branch: "kojo/A-1-x".into(),
            holder: "dead".into(),
            work_item_id: "A-1".into(),
            base_sha: "abc".into(),
            acquired_at: 0,
            expires_at: 1,
        };
        assert!(q.acquire_lease(&old, 0).unwrap());
        let wins = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for n in 0..20 {
                let (q, wins) = (&q, &wins);
                s.spawn(move || {
                    let l = BranchLease {
                        branch: "kojo/A-1-x".into(),
                        holder: format!("w{n}"),
                        work_item_id: "A-1".into(),
                        base_sha: "abc".into(),
                        acquired_at: 100,
                        expires_at: 10_000,
                    };
                    if q.acquire_lease(&l, 100).unwrap() {
                        wins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(wins.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn old_file(p: &Path, body: &str, age_secs: u64) {
        fs::write(p, body).unwrap();
        let f = fs::OpenOptions::new().write(true).open(p).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs))
            .unwrap();
    }

    /// Link n of a breaker chain: the first link, then "<first>.next.<n>".
    fn chain_link(first: &Path, n: usize) -> PathBuf {
        if n == 0 {
            first.to_path_buf()
        } else {
            suffixed(first, &format!(".next.{n}"))
        }
    }

    fn lease_for(holder: &str) -> BranchLease {
        BranchLease {
            branch: "kojo/A-1-x".into(),
            work_item_id: "A-1".into(),
            holder: holder.into(),
            base_sha: "s".into(),
            acquired_at: 100,
            expires_at: 10_000,
        }
    }

    #[test]
    fn stale_lock_with_contenders_has_exactly_one_winner() {
        for round in 0..50 {
            let d = tempfile::tempdir().unwrap();
            let q = LocalQueue::new(d.path());
            let lp = q.lease_path("kojo/A-1-x");
            fs::create_dir_all(lp.parent().unwrap()).unwrap();
            old_file(&lp.with_extension("json.lock"), "dead-holder\n", 120);
            let wins = std::sync::atomic::AtomicUsize::new(0);
            let gate = std::sync::Barrier::new(8);
            std::thread::scope(|s| {
                for i in 0..8 {
                    let (q, wins, gate) = (&q, &wins, &gate);
                    s.spawn(move || {
                        gate.wait();
                        if q.acquire_lease(&lease_for(&format!("w{i}")), 100).unwrap() {
                            wins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    });
                }
            });
            assert_eq!(
                wins.load(std::sync::atomic::Ordering::SeqCst),
                1,
                "round {round}"
            );
            assert!(!lp.with_extension("json.lock").exists(), "lock released");
            let leftovers: Vec<_> = fs::read_dir(lp.parent().unwrap())
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().contains(".breaker"))
                .collect();
            assert!(leftovers.is_empty(), "breakers cleaned up");
        }
    }

    #[test]
    fn unlock_never_removes_a_lock_it_does_not_own() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        let a = LeaseLock::take(&lease).unwrap();
        fs::remove_file(&lock_file).unwrap(); // broken as stale by someone else
        let b = LeaseLock::take(&lease).unwrap();
        drop(a);
        assert!(
            lock_file.exists(),
            "the old holder must not delete the new lock"
        );
        assert_eq!(fs::read_to_string(&lock_file).unwrap().trim(), b.token);
        drop(b);
        assert!(!lock_file.exists());
    }

    #[test]
    fn a_lock_is_broken_only_if_it_is_the_one_seen_stale() {
        let d = tempfile::tempdir().unwrap();
        let lock_file = d.path().join("b.json.lock");
        old_file(&lock_file, "dead\n", 120);
        let seen = stamp(&lock_file).unwrap();
        // The stale lock is replaced by a fresh one before the breaker runs.
        fs::remove_file(&lock_file).unwrap();
        fs::write(&lock_file, "live\n").unwrap();
        assert!(break_stale(&lock_file, seen).unwrap());
        assert!(lock_file.exists(), "a fresh lock is never broken");
        assert!(
            !breaker_path(&lock_file, &seen).exists(),
            "breaker released"
        );
    }

    #[test]
    fn a_stale_breaker_does_not_wedge_the_lock() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        old_file(&lock_file, "dead\n", 120);
        let seen = stamp(&lock_file).unwrap();
        let b = breaker_path(&lock_file, &seen);
        old_file(&b, "dead-breaker\n", 120);
        old_file(&chain_link(&b, 1), "dead-too\n", 120);
        let l = LeaseLock::take(&lease).unwrap();
        drop(l);
        assert!(!lock_file.exists());
    }

    #[test]
    fn lease_file_names_match_the_typescript_queue() {
        // The same vectors are asserted by packages/kojo-edge/tests/queue.test.ts.
        let q = LocalQueue::new("/q");
        let name = |b: &str| {
            q.lease_path(b)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string()
        };
        assert_eq!(name("kojo/ABC-1-x"), "kojo_ABC-1-x-1f5b8e2c6872.json");
        assert_eq!(name("a b/c.d"), "a_b_c.d-a4d325b993b3.json");
    }

    #[test]
    fn four_stale_breaker_links_are_walked_and_the_lock_is_taken() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        old_file(&lock_file, "dead\n", 120);
        let seen = stamp(&lock_file).unwrap();
        let first = breaker_path(&lock_file, &seen);
        let mut links = Vec::new();
        for n in 0..4 {
            let link = chain_link(&first, n);
            old_file(&link, &format!("dead-link-{n}\n"), 120);
            links.push(link);
        }
        let l = LeaseLock::take_within(&lease, 2_000).expect("all-stale chain is cleared");
        drop(l);
        assert!(!lock_file.exists());
        for p in links {
            assert!(!p.exists(), "stale link {} cleaned up", p.display());
        }
    }

    #[test]
    fn a_branch_past_the_breaker_cap_fails_closed_with_a_clear_error() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        old_file(&lock_file, "dead\n", 120);
        let seen = stamp(&lock_file).unwrap();
        let first = breaker_path(&lock_file, &seen);
        for n in 0..BREAKER_CHAIN {
            old_file(&chain_link(&first, n), &format!("dead-link-{n}\n"), 120);
        }
        let t = std::time::Instant::now();
        let e = LeaseLock::take_within(&lease, 2_000)
            .err()
            .expect("fails closed");
        assert!(e.0.contains("failing closed"), "{}", e.0);
        assert!(
            e.0.contains(&format!("{}.breaker.*", lock_file.display())),
            "names the files to delete: {}",
            e.0
        );
        assert!(
            e.0.contains("First confirm no kojo process is running"),
            "says to stop kojo first: {}",
            e.0
        );
        assert!(lock_file.exists(), "the stale lock is left alone");
        assert!(t.elapsed().as_millis() < 1_000);
    }

    #[test]
    fn a_lock_path_that_is_a_directory_errors_within_the_deadline() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        fs::create_dir(&lock_file).unwrap();
        let f = fs::File::open(&lock_file).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(120))
            .unwrap();
        let t = std::time::Instant::now();
        let e = LeaseLock::take_within(&lease, 300)
            .err()
            .expect("errors out");
        assert!(e.0.contains("busy"), "{}", e.0);
        let ms = t.elapsed().as_millis();
        assert!((300..2_000).contains(&ms), "waited {ms} ms");
        assert!(lock_file.is_dir(), "the directory is left alone");
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_lock_path_errors_instead_of_spinning() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        std::os::unix::fs::symlink(d.path().join("missing-target"), &lock_file).unwrap();
        let t = std::time::Instant::now();
        let e = LeaseLock::take_within(&lease, 200)
            .err()
            .expect("errors out");
        assert!(
            e.0.contains("cannot be read") || e.0.contains("busy"),
            "{}",
            e.0
        );
        assert!(t.elapsed().as_millis() < 2_000);
    }

    #[test]
    fn a_live_breaker_makes_take_back_off_and_honour_the_deadline() {
        let d = tempfile::tempdir().unwrap();
        let lease = d.path().join("b.json");
        let lock_file = lease.with_extension("json.lock");
        old_file(&lock_file, "dead\n", 120);
        let seen = stamp(&lock_file).unwrap();
        fs::write(breaker_path(&lock_file, &seen), "live\n").unwrap();
        let t = std::time::Instant::now();
        assert!(LeaseLock::take_within(&lease, 300).is_err());
        let ms = t.elapsed().as_millis();
        assert!((300..2_000).contains(&ms), "waited {ms} ms");
    }

    /// One contender process for the multi-process race below. Does nothing unless run by it.
    #[test]
    fn lease_race_child() {
        let (Ok(dir), Ok(holder)) = (
            std::env::var("KOJO_RACE_DIR"),
            std::env::var("KOJO_RACE_HOLDER"),
        ) else {
            return;
        };
        let dir = PathBuf::from(dir);
        fs::write(dir.join(format!("ready-{holder}")), "").unwrap();
        while !dir.join("go").exists() {
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        let q = LocalQueue::new(dir.join("q"));
        if q.acquire_lease(&lease_for(&holder), 100).unwrap() {
            println!("RACE-RESULT WON {holder}");
        }
    }

    #[test]
    fn processes_racing_a_stale_lock_and_stale_breakers_have_one_winner() {
        let exe = std::env::current_exe().unwrap();
        for round in 0..25 {
            let d = tempfile::tempdir().unwrap();
            let q = LocalQueue::new(d.path().join("q"));
            let lp = q.lease_path("kojo/A-1-x");
            fs::create_dir_all(lp.parent().unwrap()).unwrap();
            let lock_file = lp.with_extension("json.lock");
            old_file(&lock_file, "dead-holder\n", 120);
            let seen = stamp(&lock_file).unwrap();
            old_file(&suffixed(&lock_file, ".breaker"), "dead-old-breaker\n", 120);
            // A stale lock plus a chain of 4 stale breaker links.
            let first = breaker_path(&lock_file, &seen);
            for n in 0..4 {
                old_file(&chain_link(&first, n), &format!("dead-link-{n}\n"), 120);
            }
            let kids: Vec<_> = (0..8)
                .map(|i| {
                    Command::new(&exe)
                        .args([
                            "--exact",
                            "adapters::tests::lease_race_child",
                            "--nocapture",
                            "--test-threads=1",
                        ])
                        .env("KOJO_RACE_DIR", d.path())
                        .env("KOJO_RACE_HOLDER", format!("p{i}"))
                        .env("KOJO_RACE_PAUSE", "1")
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                        .unwrap()
                })
                .collect();
            let t = std::time::Instant::now();
            while (0..8).any(|i| !d.path().join(format!("ready-p{i}")).exists()) {
                assert!(t.elapsed().as_secs() < 30, "children did not start");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            fs::write(d.path().join("go"), "").unwrap();
            let wins: usize = kids
                .into_iter()
                .map(|k| {
                    let out = k.wait_with_output().unwrap();
                    String::from_utf8_lossy(&out.stdout)
                        .matches("RACE-RESULT WON")
                        .count()
                })
                .sum();
            assert_eq!(wins, 1, "round {round}: {wins} processes won the lease");
        }
    }

    #[test]
    fn a_legacy_lease_still_blocks_and_is_cleared_with_the_hashed_one() {
        let d = tempfile::tempdir().unwrap();
        let q = LocalQueue::new(d.path());
        let legacy = q.legacy_lease_path("kojo/A-1-x");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, serde_json::to_string(&lease_for("other")).unwrap()).unwrap();
        assert!(
            !q.acquire_lease(&lease_for("me"), 100).unwrap(),
            "an unexpired legacy lease held by another blocks"
        );
        assert!(legacy.exists());
        assert!(
            q.acquire_lease(&lease_for("me"), 20_000).unwrap(),
            "an expired legacy lease is taken over"
        );
        assert!(!legacy.exists(), "the expired legacy lease is deleted");
        fs::write(&legacy, serde_json::to_string(&lease_for("me")).unwrap()).unwrap();
        assert!(
            q.acquire_lease(&lease_for("me"), 100).unwrap(),
            "our own legacy lease"
        );
        assert!(!legacy.exists());
        fs::write(&legacy, serde_json::to_string(&lease_for("me")).unwrap()).unwrap();
        q.release_lease("kojo/A-1-x", "me").unwrap();
        assert!(
            !legacy.exists() && !q.lease_path("kojo/A-1-x").exists(),
            "release removes both"
        );
    }

    #[test]
    fn branches_that_sanitize_alike_get_different_lease_files() {
        let d = tempfile::tempdir().unwrap();
        let q = LocalQueue::new(d.path());
        assert_ne!(q.lease_path("a/b"), q.lease_path("a_b"));
        let mut one = lease_for("m1");
        one.branch = "a/b".into();
        let mut two = lease_for("m2");
        two.branch = "a_b".into();
        assert!(q.acquire_lease(&one, 100).unwrap());
        assert!(
            q.acquire_lease(&two, 100).unwrap(),
            "a_b is a different branch"
        );
    }

    #[test]
    fn local_queue_leases_are_exclusive() {
        let d = tempfile::tempdir().unwrap();
        let q = LocalQueue::new(d.path());
        let mut l = BranchLease {
            branch: "kojo/A-1-x".into(),
            work_item_id: "A-1".into(),
            holder: "m1".into(),
            base_sha: "s".into(),
            acquired_at: 0,
            expires_at: 100,
        };
        assert!(q.acquire_lease(&l, 1).unwrap());
        l.holder = "m2".into();
        assert!(!q.acquire_lease(&l, 50).unwrap());
        assert!(
            q.acquire_lease(&l, 100).unwrap(),
            "expired lease can be taken over"
        );
        assert!(q.release_lease("kojo/A-1-x", "m1").is_err());
        q.release_lease("kojo/A-1-x", "m2").unwrap();
        q.publish("kojo.intake", &json!({"id": 1})).unwrap();
        assert!(!q.stopped().unwrap());
        fs::write(d.path().join("STOP"), "").unwrap();
        assert!(q.stopped().unwrap());
    }

    #[test]
    fn command_adapter_round_trip() {
        let a = CommandAdapter {
            slot: Slot::Runtime,
            command: r#"cat >/dev/null; echo '{"ok":true,"result":"run-1"}'"#.into(),
        };
        let job = StationJob {
            station: "maker".into(),
            work_item_id: "A-1".into(),
            sha: None,
            fresh_context: false,
        };
        assert_eq!(a.dispatch(&job).unwrap(), "run-1");
        let bad = CommandAdapter {
            slot: Slot::Runtime,
            command: "exit 3".into(),
        };
        assert!(bad.dispatch(&job).is_err());
    }

    #[test]
    fn url_template() {
        let p = UrlTemplatePreview {
            pattern: "https://pr-{pr}.example.com/{sha}".into(),
        };
        assert_eq!(
            p.url_for("7", "abc").unwrap().unwrap(),
            "https://pr-7.example.com/abc"
        );
    }
}
