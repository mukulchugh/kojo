//! The sandbox lifecycle contract for `adapters.environment`.
//!
//! Core owns the request and reply shapes and their checks; the adapter does the work.
//! An adapter command reads one JSON request on stdin and answers one JSON line on stdout.
//!
//! Hygiene every adapter owes:
//! - Every request carries the effective [`CleanupPolicy`].
//! - `bindConnectors` carries a run's whole connector set and replaces the one before. With
//!   `stationProfiles`, give each connector the profile's mode, not the connector's own.
//! - A request carries `warm` when the config asks for a [`WarmPolicy`]. The adapter boots from
//!   that snapshot, or boots cold when the policy allows it, and says which in `bootMode`.
//! - `teardown` ends every run (see [`Reason`]). The adapter stops every process the run
//!   started, removes per-run scratch checkouts, temp files and stale build outputs, and
//!   reports what [`Remaining`]. It never deletes the saved environment the id points at.
//! - Core runs the adapter command in its own process group and reaps the whole group when
//!   the call ends, fails or times out.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::profiles;

/// Shape of a saved environment id. The schema holds the same pattern.
pub const ENVIRONMENT_ID_PATTERN: &str = "^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$";

/// The five lifecycle operations. Any other `op` is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    Create,
    Configure,
    Isolate,
    BindConnectors,
    Teardown,
}

/// Why a run is torn down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    StepComplete,
    StepFailed,
    IdleTimeout,
    PostReview,
    PostMerge,
    DiskPressure,
}

/// Disk and process hygiene limits, from `adapters.environment.options`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CleanupPolicy {
    pub idle_ttl_minutes: u64,
    pub max_disk_percent: u64,
    pub max_scratch_dirs: u64,
    pub kill_grace_seconds: u64,
}

impl Default for CleanupPolicy {
    fn default() -> Self {
        Self {
            idle_ttl_minutes: 30,
            max_disk_percent: 80,
            max_scratch_dirs: 3,
            kill_grace_seconds: 10,
        }
    }
}

impl CleanupPolicy {
    /// The policy a config asks for, with the default for every field it leaves out.
    pub fn from_config(cfg: &Value) -> Self {
        let d = Self::default();
        let get = |k: &str, d: u64| option(cfg, k).and_then(Value::as_u64).unwrap_or(d);
        Self {
            idle_ttl_minutes: get("idleTtlMinutes", d.idle_ttl_minutes),
            max_disk_percent: get("maxDiskPercent", d.max_disk_percent),
            max_scratch_dirs: get("maxScratchDirs", d.max_scratch_dirs),
            kill_grace_seconds: get("killGraceSeconds", d.kill_grace_seconds),
        }
    }
}

/// How a run started: from the warm setup, cold as configured, or cold because warming failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BootMode {
    Warm,
    Cold,
    ColdFallback,
}

/// Snapshot and cache reuse, from `adapters.environment.options`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarmPolicy {
    pub warm_snapshot_id: Option<String>,
    pub cache_key: Option<String>,
    #[serde(default)]
    pub cache_paths: Vec<String>,
    pub pre_warm_command: Option<String>,
    #[serde(default = "yes")]
    pub fallback_to_cold_boot: bool,
}

fn yes() -> bool {
    true
}

impl WarmPolicy {
    /// The policy a config asks for, `None` when it names no snapshot, cache or command. An
    /// option the schema refuses is an error.
    pub fn from_config(cfg: &Value) -> Result<Option<Self>, String> {
        let named = ["warmSnapshotId", "cacheKey", "cachePaths", "preWarmCommand"];
        if !named.iter().any(|k| option(cfg, k).is_some()) {
            return Ok(None);
        }
        let at = "adapters.environment.options";
        let errs = crate::config::validate_value(cfg);
        if let Some(e) = errs.iter().find(|e| e.path.contains(at)) {
            return Err(format!("{}: {}", e.path, e.msg));
        }
        Self::deserialize(&cfg["adapters"]["environment"]["options"])
            .map(Some)
            .map_err(|e| format!("{at}: {e}"))
    }
}

fn option<'a>(cfg: &'a Value, key: &str) -> Option<&'a Value> {
    cfg.pointer("/adapters/environment/options")?.get(key)
}

/// One lifecycle request, as sent to the adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub op: Op,
    /// `<owner>/<name>`.
    pub repo: String,
    pub environment_id: Option<String>,
    #[serde(default)]
    pub connectors: Vec<String>,
    /// `<station>` or `<station>.<run>`.
    pub profile: String,
    pub cleanup: CleanupPolicy,
    /// Absent when nothing warm is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm: Option<WarmPolicy>,
    /// Set on `teardown` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

impl Request {
    /// A request carrying the configured environment id, cleanup and warm policy. [`call`]
    /// refuses a config whose warm policy is not valid.
    pub fn new(cfg: &Value, op: Op, repo: &str, profile: &str) -> Self {
        Self {
            op,
            repo: repo.into(),
            environment_id: option(cfg, "environmentId")
                .and_then(Value::as_str)
                .map(String::from),
            connectors: Vec::new(),
            profile: profile.into(),
            cleanup: CleanupPolicy::from_config(cfg),
            warm: WarmPolicy::from_config(cfg).ok().flatten(),
            reason: None,
        }
    }

    /// Why Core will not send this request, if it will not.
    pub fn problem(&self) -> Option<String> {
        let repo_ok = self.repo.split_once('/').is_some_and(|(o, n)| {
            !o.is_empty()
                && !n.is_empty()
                && !n.contains('/')
                && !self.repo.contains(char::is_whitespace)
        });
        if !repo_ok {
            return Some("repo must be <owner>/<name>".into());
        }
        if self.profile.is_empty() {
            return Some("profile must name a station or station.run".into());
        }
        if self.reason.is_some() != (self.op == Op::Teardown) {
            return Some("teardown needs a reason, and only teardown takes one".into());
        }
        if self.op != Op::BindConnectors && !self.connectors.is_empty() {
            return Some("only bindConnectors may carry connectors".into());
        }
        None
    }
}

/// What a teardown leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remaining {
    /// Processes started by the run that are still alive.
    pub processes: u64,
    pub scratch_dirs: u64,
    pub disk_percent: u64,
}

impl Remaining {
    /// Which limit of `max` this breaks, if any.
    pub fn over(&self, max: &CleanupPolicy) -> Option<String> {
        if self.processes > 0 {
            return Some(format!("teardown left {} processes", self.processes));
        }
        if self.scratch_dirs > max.max_scratch_dirs {
            return Some(format!(
                "teardown left {} scratch dirs (max {})",
                self.scratch_dirs, max.max_scratch_dirs
            ));
        }
        (self.disk_percent > max.max_disk_percent).then(|| {
            format!(
                "teardown left disk at {}% (max {}%)",
                self.disk_percent, max.max_disk_percent
            )
        })
    }
}

/// One adapter reply.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub ok: bool,
    #[serde(default)]
    pub environment_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    /// Required from `teardown`.
    #[serde(default)]
    pub remaining: Option<Remaining>,
    #[serde(default)]
    pub boot_mode: Option<BootMode>,
}

/// Read the adapter's answer to `req`. A teardown that cannot show it cleaned up is an error.
pub fn parse_reply(req: &Request, stdout: &str) -> Result<Reply, String> {
    let reply: Reply = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("adapter reply is not one JSON object: {e}"))?;
    if !reply.ok {
        return Err(reply
            .error
            .unwrap_or_else(|| "adapter said not ok, with no error text".into()));
    }
    let id_ok = reply.environment_id.as_deref().is_some_and(|id| {
        regex::Regex::new(ENVIRONMENT_ID_PATTERN).is_ok_and(|re| re.is_match(id))
    });
    if !id_ok {
        return Err("adapter reply has no valid environmentId".into());
    }
    let must_be_warm = req.warm.as_ref().is_some_and(|w| !w.fallback_to_cold_boot);
    if must_be_warm && reply.boot_mode.is_some_and(|b| b != BootMode::Warm) {
        return Err("adapter booted cold, and fallbackToColdBoot is false".into());
    }
    if req.op == Op::Teardown {
        let left = reply
            .remaining
            .ok_or("teardown reply does not report what remains")?;
        if let Some(why) = left.over(&req.cleanup) {
            return Err(why);
        }
    }
    Ok(reply)
}

/// Check the request, run the configured adapter command and check its reply.
pub fn call(cfg: &Value, req: &Request, timeout: Duration) -> Result<Reply, String> {
    if let Some(p) = req.problem() {
        return Err(p);
    }
    WarmPolicy::from_config(cfg)?;
    if req.op == Op::BindConnectors {
        if let Some(p) = profiles::bind_problem(cfg, &req.profile, &req.connectors) {
            return Err(p);
        }
    }
    let command = cfg
        .pointer("/adapters/environment/command")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .ok_or("adapters.environment has no command for Core to run")?;
    let input = serde_json::to_string(req).map_err(|e| e.to_string())?;
    let grace = Duration::from_secs(req.cleanup.kill_grace_seconds);
    parse_reply(req, &run(command, input, timeout, grace)?)
}

/// Run a shell command in its own process group. Nothing it left in the group outlives it.
fn run(command: &str, input: String, timeout: Duration, grace: Duration) -> Result<String, String> {
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("adapter command did not start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A command may exit without reading; its status and reply decide the outcome.
        std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    }
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(None) if started.elapsed() < timeout => std::thread::sleep(POLL),
            other => break other,
        }
    };
    reap(&mut child, grace);
    // Bounded: a process that left the group may still hold the pipe open.
    let read = |rx: Receiver<String>| rx.recv_timeout(Duration::from_secs(1));
    match status.map_err(|e| e.to_string())? {
        None => Err(format!("adapter command timed out after {timeout:?}")),
        Some(s) if !s.success() => Err(format!(
            "adapter command exited {s}: {}",
            read(err).unwrap_or_default().trim()
        )),
        Some(_) => read(out).map_err(|_| "adapter left its stdout open".into()),
    }
}

const POLL: Duration = Duration::from_millis(15);

fn drain(pipe: Option<impl Read + Send + 'static>) -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut bytes);
        }
        let _ = tx.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    rx
}

/// Stop the child's process group: ask first, force after `grace`.
fn reap(child: &mut Child, grace: Duration) {
    if cfg!(unix) && signal_group(child.id(), "TERM") {
        let deadline = Instant::now() + grace;
        loop {
            // Collect the shell so it stops counting as a member of the group.
            let _ = child.try_wait();
            if !signal_group(child.id(), "0") || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(POLL);
        }
        signal_group(child.id(), "KILL");
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Signal every process in a group. False when the group is already empty.
pub(crate) fn signal_group(pgid: u32, signal: &str) -> bool {
    Command::new("kill")
        .args([&format!("-{signal}"), "--", &format!("-{pgid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(options: Value) -> Value {
        json!({"adapters": {"environment": {"kind": "custom", "command": "true", "options": options}}})
    }

    fn request(op: Op) -> Request {
        let mut r = Request::new(&config(json!({})), op, "owner/name", "maker");
        r.reason = (op == Op::Teardown).then_some(Reason::StepComplete);
        r
    }

    #[test]
    fn environment_lifecycle_ops() {
        let names = [
            "create",
            "configure",
            "isolate",
            "bindConnectors",
            "teardown",
        ];
        for name in names {
            let op: Op = serde_json::from_value(json!(name)).unwrap();
            assert_eq!(serde_json::to_value(op).unwrap(), json!(name));
        }
        let mut wire = serde_json::to_value(request(Op::Create)).unwrap();
        assert!(serde_json::from_value::<Request>(wire.clone()).is_ok());
        for bad in ["destroy", "Create", "bind_connectors", ""] {
            wire["op"] = json!(bad);
            assert!(
                serde_json::from_value::<Request>(wire.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn every_request_carries_the_cleanup_policy() {
        let cfg = config(json!({"environmentId": "env-1", "maxScratchDirs": 0}));
        let wire = serde_json::to_value(Request::new(&cfg, Op::Isolate, "o/n", "critic")).unwrap();
        assert_eq!(
            wire,
            json!({"op": "isolate", "repo": "o/n", "environmentId": "env-1", "connectors": [], "profile": "critic",
                "cleanup": {"idleTtlMinutes": 30, "maxDiskPercent": 80, "maxScratchDirs": 0, "killGraceSeconds": 10}})
        );
    }

    #[test]
    fn requests_core_will_not_send() {
        assert_eq!(request(Op::Teardown).problem(), None);
        let cases: [fn(&mut Request); 5] = [
            |r| r.repo = "no-owner".into(),
            |r| r.repo = "a/b/c".into(),
            |r| r.profile.clear(),
            |r| r.reason = None,
            |r| r.connectors = vec!["chat".into()],
        ];
        for break_it in cases {
            let mut r = request(Op::Teardown);
            break_it(&mut r);
            assert!(r.problem().is_some(), "{r:?}");
        }
        let mut r = request(Op::Create);
        r.reason = Some(Reason::PostMerge);
        assert!(r.problem().is_some());
    }

    #[test]
    fn teardown_reply_must_prove_it_cleaned_up() {
        let req = request(Op::Teardown);
        let reply = |remaining: Value| {
            parse_reply(
                &req,
                &json!({"ok": true, "environmentId": "env-1", "remaining": remaining}).to_string(),
            )
        };
        assert!(reply(json!({"processes": 0, "scratchDirs": 3, "diskPercent": 80})).is_ok());
        for bad in [
            Value::Null,
            json!({"processes": 1, "scratchDirs": 0, "diskPercent": 10}),
            json!({"processes": 0, "scratchDirs": 4, "diskPercent": 10}),
            json!({"processes": 0, "scratchDirs": 0, "diskPercent": 81}),
            json!({"processes": 0, "scratchDirs": 0}),
        ] {
            assert!(reply(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn reply_needs_ok_and_a_well_formed_id() {
        let req = request(Op::Create);
        assert!(parse_reply(&req, "{\"ok\":true,\"environmentId\":\"env-1\"}\n").is_ok());
        assert_eq!(
            parse_reply(&req, r#"{"ok":false,"error":"quota"}"#),
            Err("quota".into())
        );
        for bad in [
            r#"{"ok":true}"#,
            r#"{"ok":true,"environmentId":"a b"}"#,
            "not json",
        ] {
            assert!(parse_reply(&req, bad).is_err(), "{bad}");
        }
    }

    /// A zombie still answers `kill -0`, so read the process state instead.
    #[cfg(unix)]
    fn alive(pid: &str) -> bool {
        let out = Command::new("ps")
            .args(["-o", "stat=", "-p", pid.trim()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&out.stdout);
        !state.trim().is_empty() && !state.trim().starts_with('Z')
    }

    #[cfg(unix)]
    #[test]
    fn call_reaps_every_process_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let ok = r#"echo '{"ok":true,"environmentId":"env-1"}'"#;
        // Left behind after a reply, left behind by a hang, and one that ignores the stop signal.
        let scripts = [
            format!("sleep 30 & echo $! > PID; {ok}"),
            "sleep 30 & echo $! > PID; sleep 30".into(),
            format!("trap '' TERM; sleep 30 & echo $! > PID; {ok}"),
        ];
        for (i, script) in scripts.iter().enumerate() {
            let pid_file = dir.path().join(format!("pid{i}"));
            let mut cfg = config(json!({"killGraceSeconds": 1}));
            cfg["adapters"]["environment"]["command"] =
                json!(script.replace("PID", &pid_file.display().to_string()));
            let req = Request::new(&cfg, Op::Create, "o/n", "maker");
            let timeout = Duration::from_secs(if i == 1 { 1 } else { 20 });
            let res = call(&cfg, &req, timeout);
            assert_eq!(res.is_ok(), i != 1, "{i}: {res:?}");
            let pid = std::fs::read_to_string(&pid_file).unwrap();
            assert!(!alive(&pid), "script {i} left process {pid}");
        }
    }

    #[test]
    fn a_refused_request_never_runs_the_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let mut cfg = config(json!({}));
        cfg["adapters"]["environment"]["command"] = json!(format!("touch {}", marker.display()));
        let mut req = Request::new(&cfg, Op::BindConnectors, "o/n", "maker");
        req.connectors = vec!["chat".into()];
        assert!(call(&cfg, &req, Duration::from_secs(5)).is_err());
        assert!(!marker.exists());
    }
}
