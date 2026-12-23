//! Per-run scratch folders on this machine, and their cleanup.
//!
//! A run keeps its checkouts, artifacts and temp files under `<root>/<run id>`. Every process
//! it starts gets its own process group, recorded in that folder, so a later call can stop it.
//! On Linux a process that left its group is still found by the run tag in its environment.
//! Core deletes only folders it marked, under a root it marked.

use std::collections::HashSet;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::environment::{signal_group, CleanupPolicy, Reason, Remaining};

/// Run ids name one folder under the root, so they hold no separators and no leading dot.
pub const RUN_ID_PATTERN: &str = "^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$";

const ROOT_MARKER: &str = ".kojo-sandbox";
const RUN_MARKER: &str = ".kojo-run";
const RUN_TAG: &str = "KOJO_RUN_DIR";
const STEP_TAG: &str = "KOJO_STEP";
const POLL: Duration = Duration::from_millis(50);

/// How one step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The exit code, or `None` when a signal ended the step.
    pub code: Option<i32>,
    pub timed_out: bool,
}

/// What one garbage collection did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collected {
    pub removed: Vec<String>,
    pub remaining: Remaining,
}

type DiskProbe = Box<dyn Fn(&Path) -> Option<u64>>;

pub struct Sandbox {
    root: PathBuf,
    policy: CleanupPolicy,
    disk: DiskProbe,
}

/// `~/.cache/kojo/sandbox`, or a folder in the temp dir when there is no home.
pub fn default_root() -> PathBuf {
    match std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        Some(home) => PathBuf::from(home).join(".cache/kojo/sandbox"),
        None => std::env::temp_dir().join("kojo-sandbox"),
    }
}

impl Sandbox {
    /// Use `root`, creating and marking it if it is new or empty. Any other folder is refused,
    /// so a mistyped path cannot put someone's files up for cleanup.
    pub fn new(root: &Path, policy: CleanupPolicy) -> Result<Self, String> {
        let fail = |e: std::io::Error| format!("sandbox root {}: {e}", root.display());
        fs::create_dir_all(root).map_err(fail)?;
        // Emptiness first: a racing first use writes the marker before any other entry.
        let empty = fs::read_dir(root).map_err(fail)?.next().is_none();
        let marker = root.join(ROOT_MARKER);
        if !marker.is_file() {
            if !empty {
                return Err(format!(
                    "{} is not a sandbox root and is not empty; pick an empty folder",
                    root.display()
                ));
            }
            fs::write(&marker, "kojo sandbox root\n").map_err(fail)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(root, fs::Permissions::from_mode(0o700)).map_err(fail)?;
            }
        }
        Ok(Self {
            root: fs::canonicalize(root).map_err(fail)?,
            policy,
            disk: Box::new(df_percent),
        })
    }

    /// Replace the disk usage probe (percent used of the filesystem holding a path).
    pub fn with_disk_probe(mut self, probe: impl Fn(&Path) -> Option<u64> + 'static) -> Self {
        self.disk = Box::new(probe);
        self
    }

    /// Create the run's folder, or reuse it, and mark it active.
    pub fn open(&self, run: &str) -> Result<PathBuf, String> {
        let dir = self.run_dir(run)?;
        if let Ok(meta) = fs::symlink_metadata(&dir) {
            let empty = meta.is_dir() && fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_none());
            if !empty && !marked(&dir) {
                return Err(format!("{} exists and is not a run folder", dir.display()));
            }
        }
        let fail = |e: std::io::Error| format!("run folder {}: {e}", dir.display());
        fs::create_dir_all(dir.join(RUN_MARKER)).map_err(fail)?;
        fs::create_dir_all(dir.join("tmp")).map_err(fail)?;
        let _ = fs::remove_file(dir.join(RUN_MARKER).join("retained"));
        touch(&dir).map_err(fail)?;
        Ok(dir)
    }

    /// Start a long-lived process for the run (preview or dev server, watcher, worker). It
    /// outlives this call and is stopped by teardown or garbage collection. Returns its group.
    pub fn start(&self, run: &str, argv: &[String]) -> Result<u32, String> {
        let dir = self.open(run)?;
        let log = fs::File::create(dir.join(format!("server-{}.log", unique())))
            .map_err(|e| e.to_string())?;
        let mut child = command(&dir, argv)?
            .env_remove(STEP_TAG)
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .spawn()
            .map_err(|e| format!("command did not start: {e}"))?;
        record(&dir, &mut child)?;
        Ok(child.id())
    }

    /// Run one step and wait for it. When it ends, every process it left is stopped; servers
    /// from [`Sandbox::start`] keep running. A step that times out stops the whole run.
    pub fn exec(&self, run: &str, argv: &[String], timeout: Duration) -> Result<Step, String> {
        let dir = self.open(run)?;
        let token = unique();
        let stdin = if std::io::stdin().is_terminal() {
            Stdio::null()
        } else {
            Stdio::inherit()
        };
        let mut child = command(&dir, argv)?
            .env(STEP_TAG, &token)
            .stdin(stdin)
            .spawn()
            .map_err(|e| format!("command did not start: {e}"))?;
        let group = child.id();
        record(&dir, &mut child)?;
        let started = Instant::now();
        let mut beat = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(None) if started.elapsed() < timeout => std::thread::sleep(POLL),
                other => break other,
            }
            if beat.elapsed() >= Duration::from_secs(1) {
                // The step may have been torn down meanwhile; the wait above then ends it.
                let _ = touch(&dir);
                beat = Instant::now();
            }
        };
        let timed_out = matches!(status, Ok(None));
        let left = if timed_out {
            self.stop(|| self.run_processes(&dir))?
        } else {
            self.stop(|| processes(&[(group, None)], STEP_TAG, &token))?
        };
        if left > 0 {
            return Err(format!("the step left {left} processes running"));
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        let _ = fs::remove_file(dir.join(RUN_MARKER).join(format!("group-{group}")));
        let _ = touch(&dir);
        Ok(Step {
            code: status.code().filter(|_| !timed_out),
            timed_out,
        })
    }

    /// End a run: stop all of its processes and delete its temp files and folder. A failed
    /// step keeps the folder for inspection, within `maxScratchDirs` and the idle TTL.
    pub fn teardown(&self, run: &str, reason: Reason) -> Result<Remaining, String> {
        let dir = self.run_dir(run)?;
        let exists = fs::symlink_metadata(&dir).is_ok();
        if exists && !marked(&dir) {
            return Err(format!("{} is not a run folder", dir.display()));
        }
        let left = self.stop(|| self.run_processes(&dir))?;
        if exists {
            remove_tree(&dir.join("tmp"))?;
            // With a survivor the folder stays, so a later call still has its record.
            if left == 0 && reason == Reason::StepFailed {
                let retained = dir.join(RUN_MARKER).join("retained");
                fs::write(retained, "failed step\n").map_err(|e| e.to_string())?;
                touch(&dir).map_err(|e| e.to_string())?;
            } else if left == 0 {
                remove_tree(&dir)?;
            }
        }
        self.trim()?;
        self.remaining(left)
    }

    /// Remove runs idle past `idleTtlMinutes`, then retained folders over the count or disk
    /// budget. A run with a fresh heartbeat that was not torn down is never removed.
    pub fn gc(&self, now: SystemTime) -> Result<Collected, String> {
        let ttl = Duration::from_secs(self.policy.idle_ttl_minutes.saturating_mul(60));
        let (mut removed, mut left) = (Vec::new(), 0);
        for (run, dir) in self.runs()? {
            if now.duration_since(heartbeat(&dir)).unwrap_or_default() <= ttl {
                continue;
            }
            let alive = self.stop(|| self.run_processes(&dir))?;
            if alive == 0 {
                remove_tree(&dir)?;
                removed.push(run);
            }
            left += alive;
        }
        removed.extend(self.trim()?);
        Ok(Collected {
            removed,
            remaining: self.remaining(left)?,
        })
    }

    fn run_dir(&self, run: &str) -> Result<PathBuf, String> {
        let ok = regex::Regex::new(RUN_ID_PATTERN).is_ok_and(|re| re.is_match(run));
        if !ok {
            return Err(format!("run id {run:?} must match {RUN_ID_PATTERN}"));
        }
        Ok(self.root.join(run))
    }

    fn runs(&self) -> Result<Vec<(String, PathBuf)>, String> {
        let entries = fs::read_dir(&self.root).map_err(|e| e.to_string())?;
        Ok(entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|run| Some((self.run_dir(&run).ok()?, run)))
            .filter(|(dir, _)| marked(dir))
            .map(|(dir, run)| (run, dir))
            .collect())
    }

    /// Folders kept after a failure, oldest first.
    fn retained(&self) -> Result<Vec<(String, PathBuf)>, String> {
        let mut kept = self.runs()?;
        kept.retain(|(_, dir)| dir.join(RUN_MARKER).join("retained").is_file());
        kept.sort_by_key(|(_, dir)| heartbeat(dir));
        Ok(kept)
    }

    fn disk_percent(&self) -> Result<u64, String> {
        (self.disk)(&self.root)
            .ok_or_else(|| format!("cannot read disk usage of {}", self.root.display()))
    }

    /// Delete retained folders, oldest first, while there are too many or the disk is too full.
    fn trim(&self) -> Result<Vec<String>, String> {
        let mut kept = self.retained()?.into_iter();
        let mut removed = Vec::new();
        while kept.len() > 0
            && (kept.len() as u64 > self.policy.max_scratch_dirs
                || self.disk_percent()? > self.policy.max_disk_percent)
        {
            if let Some((run, dir)) = kept.next() {
                remove_tree(&dir)?;
                removed.push(run);
            }
        }
        Ok(removed)
    }

    fn remaining(&self, processes: u64) -> Result<Remaining, String> {
        Ok(Remaining {
            processes,
            scratch_dirs: self.retained()?.len() as u64,
            disk_percent: self.disk_percent()?,
        })
    }

    fn run_processes(&self, dir: &Path) -> Result<Vec<u32>, String> {
        let records = fs::read_dir(dir.join(RUN_MARKER));
        let groups: Vec<(u32, Option<String>)> = records
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|e| {
                let group = e
                    .file_name()
                    .to_str()?
                    .strip_prefix("group-")?
                    .parse()
                    .ok()?;
                Some((group, Some(fs::read_to_string(e.path()).ok()?)))
            })
            .collect();
        processes(&groups, RUN_TAG, &dir.to_string_lossy())
    }

    /// Ask what `find` returns to stop, force after `killGraceSeconds`. Returns the survivors.
    fn stop(&self, find: impl Fn() -> Result<Vec<u32>, String>) -> Result<u64, String> {
        let mut pids = find()?;
        if !pids.is_empty() {
            signal("TERM", &pids);
            let deadline = Instant::now() + Duration::from_secs(self.policy.kill_grace_seconds);
            while !pids.is_empty() && Instant::now() < deadline {
                std::thread::sleep(POLL);
                pids = find()?;
            }
            // Again each round: a process may fork between the listing and the signal.
            for _ in 0..40 {
                if pids.is_empty() {
                    break;
                }
                signal("KILL", &pids);
                std::thread::sleep(POLL);
                pids = find()?;
            }
        }
        Ok(pids.len() as u64)
    }
}

fn marked(dir: &Path) -> bool {
    let real = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    real(dir) && real(&dir.join(RUN_MARKER))
}

fn touch(dir: &Path) -> std::io::Result<()> {
    fs::write(dir.join(RUN_MARKER).join("heartbeat"), "\n")
}

/// Last activity. A folder whose time cannot be read counts as fresh, so it is kept.
fn heartbeat(dir: &Path) -> SystemTime {
    let marker = dir.join(RUN_MARKER);
    fs::metadata(marker.join("heartbeat"))
        .or_else(|_| fs::metadata(&marker))
        .and_then(|m| m.modified())
        .unwrap_or_else(|_| SystemTime::now())
}

fn unique() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH);
    format!(
        "{}-{}",
        std::process::id(),
        nanos.unwrap_or_default().as_nanos()
    )
}

fn command(dir: &Path, argv: &[String]) -> Result<Command, String> {
    let (program, args) = argv.split_first().ok_or("no command to run")?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env(RUN_TAG, dir)
        .env("TMPDIR", dir.join("tmp"));
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    Ok(cmd)
}

/// Save the child's group and its start time, which tells a later call the pid was not reused.
/// A group that cannot be recorded is killed at once: nothing could stop it later.
fn record(dir: &Path, child: &mut Child) -> Result<(), String> {
    let pid = child.id();
    let saved = snapshot().and_then(|all| {
        let started = all.into_iter().find(|p| p.pid == pid);
        fs::write(
            dir.join(RUN_MARKER).join(format!("group-{pid}")),
            started.map_or_else(|| "-".into(), |p| p.started),
        )
        .map_err(|e| e.to_string())
    });
    saved.map_err(|e| {
        signal_group(pid, "KILL");
        let _ = child.wait();
        format!("cannot record process group {pid}: {e}")
    })
}

struct Proc {
    pid: u32,
    parent: u32,
    group: u32,
    zombie: bool,
    started: String,
}

fn snapshot() -> Result<Vec<Proc>, String> {
    let child = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,pgid=,stat=,lstart="])
        .env("LC_ALL", "C")
        .env("TZ", "UTC0")
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot list processes: {e}"))?;
    let lister = child.id();
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("cannot list processes: ps exited {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut w = line.split_whitespace();
            Some(Proc {
                pid: w.next()?.parse().ok()?,
                parent: w.next()?.parse().ok()?,
                group: w.next()?.parse().ok()?,
                zombie: w.next()?.starts_with('Z'),
                started: w.collect::<Vec<_>>().join(" "),
            })
        })
        .filter(|p| p.pid != lister)
        .collect())
}

/// Live processes in the given groups, or carrying `tag=value`. Never this process, its
/// parents or its own group. A group with a start time is skipped if its pid was reused.
fn processes(groups: &[(u32, Option<String>)], tag: &str, value: &str) -> Result<Vec<u32>, String> {
    let all = snapshot()?;
    let find = |pid: u32| all.iter().find(|p| p.pid == pid);
    let me = std::process::id();
    let mut family = HashSet::from([me]);
    let mut next = find(me).map(|p| p.parent);
    while let Some(pid) = next.filter(|p| *p > 1 && family.insert(*p)) {
        next = find(pid).map(|p| p.parent);
    }
    let own_group = find(me).map(|p| p.group);
    let groups: HashSet<u32> = groups
        .iter()
        .filter(|(group, started)| {
            *group > 1
                && Some(*group) != own_group
                && started
                    .as_ref()
                    .is_none_or(|s| find(*group).is_none_or(|leader| &leader.started == s))
        })
        .map(|(group, _)| *group)
        .collect();
    let entry = format!("{tag}={value}");
    Ok(all
        .iter()
        .filter(|p| !p.zombie && p.pid > 1 && !family.contains(&p.pid))
        .filter(|p| groups.contains(&p.group) || tagged(p.pid, &entry))
        .map(|p| p.pid)
        .collect())
}

/// Linux only: elsewhere a process is found by its recorded group alone.
fn tagged(pid: u32, entry: &str) -> bool {
    cfg!(target_os = "linux")
        && fs::read(format!("/proc/{pid}/environ"))
            .is_ok_and(|env| env.split(|b| *b == 0).any(|e| e == entry.as_bytes()))
}

fn signal(name: &str, pids: &[u32]) {
    // A pid that already exited makes `kill` fail; the next listing is what counts.
    let _ = Command::new("kill")
        .arg(format!("-{name}"))
        .args(pids.iter().map(u32::to_string))
        .stderr(Stdio::null())
        .status();
}

/// Delete a folder, including read-only folders inside it. Symlinks are removed, not followed.
fn remove_tree(path: &Path) -> Result<(), String> {
    fn unlock(dir: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                unlock(&entry.path());
            }
        }
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) && fs::remove_dir_all(path).is_err() {
        unlock(path);
        if let Err(e) = fs::remove_dir_all(path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("cannot delete {}: {e}", path.display()));
            }
        }
    }
    Ok(())
}

fn df_percent(path: &Path) -> Option<u64> {
    let out = Command::new("df")
        .arg("-Pk")
        .arg(path)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let used = text.lines().nth(1)?.split_whitespace();
    used.filter_map(|w| w.strip_suffix('%')?.parse().ok())
        .next()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn policy() -> CleanupPolicy {
        CleanupPolicy {
            kill_grace_seconds: 1,
            ..CleanupPolicy::default()
        }
    }

    fn sandbox(dir: &Path, policy: CleanupPolicy) -> Sandbox {
        Sandbox::new(&dir.join("root"), policy)
            .unwrap()
            .with_disk_probe(|_| Some(10))
    }

    fn sh(script: &str) -> Vec<String> {
        ["sh", "-c", script].map(String::from).to_vec()
    }

    fn run(s: &Sandbox, id: &str, script: &str) -> Step {
        s.exec(id, &sh(script), Duration::from_secs(20)).unwrap()
    }

    /// A zombie still answers `kill -0`, so read the process state instead.
    fn alive(pid: u32) -> bool {
        snapshot()
            .unwrap()
            .iter()
            .any(|p| p.pid == pid && !p.zombie)
    }

    fn pid_in(file: &Path) -> u32 {
        for _ in 0..200 {
            if let Some(pid) = fs::read_to_string(file)
                .ok()
                .and_then(|s| s.trim().parse().ok())
            {
                return pid;
            }
            std::thread::sleep(POLL);
        }
        panic!("no pid in {}", file.display());
    }

    /// Start a server through a shell that records the pid of the child doing the work.
    fn server(s: &Sandbox, id: &str, pid_file: &Path) -> u32 {
        let script = format!("sleep 60 & echo $! > {}; wait", pid_file.display());
        s.start(id, &sh(&script)).unwrap();
        pid_in(pid_file)
    }

    fn age(s: &Sandbox, id: &str, minutes: u64) {
        let file = fs::File::options()
            .write(true)
            .open(s.root.join(id).join(RUN_MARKER).join("heartbeat"))
            .unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(minutes * 60))
            .unwrap();
    }

    #[test]
    fn teardown_removes_scratch_checkouts_artifacts_and_temp_files() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        for (id, reason) in [
            ("a", Reason::StepComplete),
            ("b", Reason::PostReview),
            ("c", Reason::PostMerge),
            ("d", Reason::IdleTimeout),
            ("e", Reason::DiskPressure),
        ] {
            let dir = s.open(id).unwrap();
            let step = run(
                &s,
                id,
                "d=$KOJO_RUN_DIR; mkdir -p $d/checkout/.git $d/target/ro && echo x > $d/target/ro/out \
                 && chmod 500 $d/target/ro && echo y > \"$TMPDIR/scratch\"",
            );
            assert_eq!(step.code, Some(0));
            assert!(dir.join("tmp/scratch").is_file(), "TMPDIR is in the run");
            let left = s.teardown(id, reason).unwrap();
            assert_eq!((left.processes, left.scratch_dirs), (0, 0), "{reason:?}");
            assert!(!dir.exists(), "{reason:?}");
            assert!(s.teardown(id, reason).is_ok(), "a second teardown is fine");
        }
    }

    #[test]
    fn a_failed_step_keeps_its_folder_without_temp_files_up_to_the_cap() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(
            t.path(),
            CleanupPolicy {
                max_scratch_dirs: 2,
                ..policy()
            },
        );
        for (i, id) in ["first", "second", "third"].into_iter().enumerate() {
            let dir = s.open(id).unwrap();
            fs::write(dir.join("log"), "why it failed").unwrap();
            fs::write(dir.join("tmp/junk"), "x").unwrap();
            let left = s.teardown(id, Reason::StepFailed).unwrap();
            assert_eq!(left.scratch_dirs, (i as u64 + 1).min(2));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!s.root.join("first").exists(), "oldest goes first");
        for id in ["second", "third"] {
            assert!(s.root.join(id).join("log").is_file());
            assert!(!s.root.join(id).join("tmp").exists());
        }
        let none = sandbox(
            t.path(),
            CleanupPolicy {
                max_scratch_dirs: 0,
                ..policy()
            },
        );
        assert_eq!(
            none.teardown("second", Reason::StepFailed)
                .unwrap()
                .scratch_dirs,
            0
        );
        assert!(!s.root.join("third").exists());
    }

    #[test]
    fn a_finished_step_leaves_no_orphan_processes() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        // A plain background job, one that ignores the stop signal, and one from a failed step.
        for (i, script) in [
            "sleep 60 & echo $! > PID",
            "trap '' TERM; sleep 60 & echo $! > PID",
            "sleep 60 & echo $! > PID; exit 7",
        ]
        .iter()
        .enumerate()
        {
            let file = t.path().join(format!("pid{i}"));
            let step = run(&s, "r", &script.replace("PID", &file.display().to_string()));
            assert_eq!(step.code, Some(if i == 2 { 7 } else { 0 }));
            assert!(!alive(pid_in(&file)), "script {i} left an orphan");
        }
    }

    #[test]
    fn a_step_timeout_reaps_the_step_and_the_preview_server() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        let preview = server(&s, "r", &t.path().join("server"));
        let file = t.path().join("step");
        let script = format!("sleep 60 & echo $! > {}; sleep 60", file.display());
        let started = Instant::now();
        let step = s.exec("r", &sh(&script), Duration::from_secs(1)).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "not waited out"
        );
        assert_eq!(
            step,
            Step {
                code: None,
                timed_out: true
            }
        );
        assert!(!alive(pid_in(&file)));
        assert!(!alive(preview));
        assert!(s.root.join("r").exists(), "the caller still tears down");
    }

    #[test]
    fn a_preview_server_outlives_a_step_but_not_teardown() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        for reason in [Reason::StepComplete, Reason::StepFailed] {
            let preview = server(&s, "r", &t.path().join(format!("{reason:?}")));
            assert_eq!(run(&s, "r", "true").code, Some(0));
            assert!(alive(preview), "a step must not stop the run's server");
            assert_eq!(s.teardown("r", reason).unwrap().processes, 0);
            assert!(!alive(preview), "{reason:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn processes_that_leave_their_group_are_still_reaped() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        let file = t.path().join("step");
        run(
            &s,
            "r",
            &format!("setsid sleep 60 & echo $! > {}", file.display()),
        );
        assert!(!alive(pid_in(&file)), "after the step");
        let file = t.path().join("server");
        let script = format!("setsid sleep 60 & echo $! > {}; wait", file.display());
        s.start("r", &sh(&script)).unwrap();
        let escaped = pid_in(&file);
        assert!(alive(escaped));
        s.teardown("r", Reason::StepComplete).unwrap();
        assert!(!alive(escaped), "after teardown");
    }

    #[test]
    fn gc_reaps_idle_runs_and_leaves_active_ones() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        let idle = server(&s, "idle", &t.path().join("idle"));
        let busy = server(&s, "busy", &t.path().join("busy"));
        let kept = s.open("failed").unwrap();
        s.teardown("failed", Reason::StepFailed).unwrap();
        age(&s, "idle", 29);
        assert!(s.gc(SystemTime::now()).unwrap().removed.is_empty());
        age(&s, "idle", 31);
        age(&s, "failed", 31);
        let mut done = s.gc(SystemTime::now()).unwrap();
        done.removed.sort();
        assert_eq!(done.removed, ["failed", "idle"]);
        assert_eq!(done.remaining.processes, 0);
        assert!(!alive(idle) && !s.root.join("idle").exists() && !kept.exists());
        assert!(alive(busy) && s.root.join("busy").exists());
        s.teardown("busy", Reason::StepComplete).unwrap();
    }

    #[test]
    fn a_long_step_keeps_its_run_active() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        let step = run(
            &s,
            "r",
            "hb=$KOJO_RUN_DIR/.kojo-run/heartbeat; touch -t 200001010000 $hb; sleep 3; \
             test -n \"$(find $hb -mmin -5)\"",
        );
        assert_eq!(step.code, Some(0), "exec refreshes the heartbeat");
    }

    #[test]
    fn gc_evicts_retained_folders_until_the_disk_budget_is_met() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        for id in ["old", "mid", "new"] {
            s.open(id).unwrap();
            s.teardown(id, Reason::StepFailed).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let active = s.open("active").unwrap();
        let root = s.root.clone();
        let s = s.with_disk_probe(move |_| {
            let full = ["old", "mid"].iter().any(|id| root.join(id).exists());
            Some(if full { 95 } else { 40 })
        });
        let done = s.gc(SystemTime::now()).unwrap();
        assert_eq!(done.removed, ["old", "mid"]);
        assert_eq!(done.remaining.scratch_dirs, 1);
        assert_eq!(done.remaining.over(&s.policy), None);

        let s = s.with_disk_probe(|_| Some(95));
        let done = s.gc(SystemTime::now()).unwrap();
        assert_eq!(done.removed, ["new"]);
        assert!(active.exists(), "an active run is never removed");
        assert!(done.remaining.over(&s.policy).unwrap().contains("disk"));

        let s = s.with_disk_probe(|_| None);
        assert!(s.gc(SystemTime::now()).is_err(), "unknown is not clean");
    }

    #[test]
    fn only_folders_core_marked_are_ever_deleted() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        fs::create_dir_all(outside.join(RUN_MARKER)).unwrap();
        fs::write(outside.join("keep"), "x").unwrap();
        let s = sandbox(t.path(), policy());
        fs::create_dir(s.root.join("mine")).unwrap();
        fs::write(s.root.join("mine/file"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, s.root.join("link")).unwrap();
        for id in ["mine", "link"] {
            assert!(s.teardown(id, Reason::PostMerge).is_err(), "{id}");
            assert!(s.open(id).is_err(), "{id}");
        }
        let dir = s.open("r").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("escape")).unwrap();
        s.teardown("r", Reason::PostMerge).unwrap();
        assert!(s
            .gc(SystemTime::now() + Duration::from_secs(1 << 30))
            .is_ok());
        assert!(s.root.join("mine/file").is_file());
        assert!(outside.join("keep").is_file());
        assert!(
            Sandbox::new(&outside, policy()).is_err(),
            "a foreign folder"
        );
        assert!(!outside.join(ROOT_MARKER).exists());
    }

    #[test]
    fn run_ids_cannot_escape_the_root() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        for bad in ["", ".", "..", "../x", "a/b", "/etc", ".hidden", "-r", "a b"] {
            assert!(s.open(bad).is_err(), "{bad:?}");
            assert!(s.teardown(bad, Reason::PostMerge).is_err(), "{bad:?}");
        }
        assert!(s.open("KJO-52.proof_1").is_ok());
    }

    #[test]
    fn a_reused_pid_is_not_signalled() {
        let t = tempfile::tempdir().unwrap();
        let s = sandbox(t.path(), policy());
        let dir = s.open("r").unwrap();
        let mut cmd = Command::new("sleep");
        cmd.arg("60");
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut stranger = cmd.spawn().unwrap();
        let record = dir
            .join(RUN_MARKER)
            .join(format!("group-{}", stranger.id()));
        fs::write(record, "Thu Jan 1 00:00:00 1970").unwrap();
        s.teardown("r", Reason::StepComplete).unwrap();
        assert!(alive(stranger.id()));
        stranger.kill().unwrap();
        stranger.wait().unwrap();
    }
}
