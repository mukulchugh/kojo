//! `kojo sandbox`: per-run scratch folders, and the cleanup of what a run leaves behind.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use clap::{Args, Subcommand};
use kojo_core::environment::{CleanupPolicy, Reason, Remaining, WarmPolicy};
use kojo_core::post_guard::overlaps_state;
use kojo_core::sandbox::{default_root, Sandbox, WarmResult};
use serde_json::{json, Value};

#[derive(Args)]
pub struct Scope {
    /// Folder that holds the run folders (default: ~/.cache/kojo/sandbox). Must be new, empty
    /// or already a sandbox root.
    #[arg(long)]
    root: Option<PathBuf>,
    /// kojo.json whose adapters.environment.options set the limits (default: the repo's).
    #[arg(long)]
    config: Option<PathBuf>,
}

#[derive(Args)]
pub struct Run {
    /// Run id, for example a card id and station: KJO-1-critic.
    #[arg(long = "run", value_name = "ID")]
    id: String,
    #[command(flatten)]
    scope: Scope,
}

#[derive(Subcommand)]
pub enum SandboxWhat {
    /// Create (or reuse) the run's scratch folder and print its path.
    Open(Run),
    /// Fill the run's warm cache and print the result as JSON. Exit: 0 warm, cold or an allowed
    /// cold fallback, 1 when warming failed and fallbackToColdBoot is false.
    Warm {
        #[command(flatten)]
        run: Run,
        /// A preWarmCommand over this many seconds counts as failed.
        #[arg(long, default_value_t = 1800)]
        timeout_seconds: u64,
    },
    /// Run one step, then stop every process it left. Exit: the step's code, 124 on timeout.
    Exec {
        #[command(flatten)]
        run: Run,
        /// A step over this many seconds stops every process of the run.
        #[arg(long, default_value_t = 1800)]
        timeout_seconds: u64,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Start a preview or dev server, watcher or worker that lives until teardown or gc.
    Start {
        #[command(flatten)]
        run: Run,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Stop the run's processes and delete its folder (a failed step keeps it for a while).
    Teardown {
        #[command(flatten)]
        run: Run,
        /// step-complete, step-failed, idle-timeout, post-review, post-merge or disk-pressure.
        #[arg(long)]
        reason: String,
    },
    /// Remove idle runs, then kept folders over the count or disk budget.
    Gc(Scope),
}

pub fn run(what: SandboxWhat) -> i32 {
    dispatch(what).unwrap_or_else(|e| {
        eprintln!("kojo sandbox: {e}");
        1
    })
}

fn dispatch(what: SandboxWhat) -> Result<i32, String> {
    match what {
        SandboxWhat::Open(run) => {
            let (sandbox, _) = open(&run.scope)?;
            println!("{}", sandbox.open(&run.id)?.display());
            Ok(0)
        }
        SandboxWhat::Warm {
            run,
            timeout_seconds,
        } => {
            let (sandbox, _, cfg) = open_with_config(&run.scope)?;
            let warm = WarmPolicy::from_config(&cfg)?;
            let timeout = Duration::from_secs(timeout_seconds);
            let done: WarmResult = sandbox.prepare_warm(&run.id, warm.as_ref(), timeout)?;
            println!("{}", json!(done));
            Ok(i32::from(!done.ok))
        }
        SandboxWhat::Exec {
            run,
            timeout_seconds,
            command,
        } => {
            let (sandbox, _) = open(&run.scope)?;
            let timeout = Duration::from_secs(timeout_seconds);
            let step = sandbox.exec(&run.id, &command, timeout)?;
            if step.timed_out {
                eprintln!("kojo sandbox exec: the step passed {timeout_seconds}s; every process of run {} was stopped", run.id);
                return Ok(124);
            }
            Ok(step.code.unwrap_or(1))
        }
        SandboxWhat::Start { run, command } => {
            let (sandbox, _) = open(&run.scope)?;
            let group = sandbox.start(&run.id, &command)?;
            println!("{group}");
            Ok(0)
        }
        SandboxWhat::Teardown { run, reason } => {
            let reason: Reason = serde_json::from_value(json!(reason))
                .map_err(|_| format!("unknown --reason {reason:?}"))?;
            let (sandbox, policy) = open(&run.scope)?;
            let left = sandbox.teardown(&run.id, reason)?;
            Ok(report(&policy, left, Vec::new(), json!({})))
        }
        SandboxWhat::Gc(scope) => {
            let (sandbox, policy) = open(&scope)?;
            let done = sandbox.gc(SystemTime::now())?;
            let out = json!({"removed": done.removed});
            Ok(report(&policy, done.remaining, done.errors, out))
        }
    }
}

/// The policy comes from `--config`, else the repo's kojo.json, else the defaults.
fn open(scope: &Scope) -> Result<(Sandbox, CleanupPolicy), String> {
    open_with_config(scope).map(|(sandbox, policy, _)| (sandbox, policy))
}

fn open_with_config(scope: &Scope) -> Result<(Sandbox, CleanupPolicy, Value), String> {
    let path = scope
        .config
        .clone()
        .unwrap_or_else(|| crate::resolve_root(None).join(kojo_core::CONFIG_NAME));
    let cfg = if scope.config.is_none() && !path.exists() {
        Value::Null
    } else {
        std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?
    };
    let policy = CleanupPolicy::from_config(&cfg);
    let root = scope.root.clone().unwrap_or_else(default_root);
    // Before Sandbox::new, which creates and marks the folder.
    if overlaps_state(&root) {
        return Err(format!(
            "{} is, holds or sits in the guard's state folder; pick another --root",
            root.display()
        ));
    }
    Ok((Sandbox::new(&root, policy)?, policy, cfg))
}

fn report(policy: &CleanupPolicy, left: Remaining, mut why: Vec<String>, mut out: Value) -> i32 {
    why.extend(left.over(policy));
    out["ok"] = json!(why.is_empty());
    out["remaining"] = json!(left);
    if !why.is_empty() {
        out["error"] = json!(why.join("; "));
    }
    println!("{out}");
    i32::from(!why.is_empty())
}
