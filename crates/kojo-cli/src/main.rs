//! `kojo`: one binary for the Kojo software factory.
//! Simple outside (`kojo init`, `kojo doctor`, one `kojo.json`), deterministic inside.

mod doctor;
mod gh;
mod init;
mod mcp;
mod sandbox;

use clap::{Args, Parser, Subcommand, ValueEnum};
use kojo_core::gates::{self, Ctx};
use kojo_core::report::Report;
use kojo_core::{config, guard, install};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "kojo",
    version,
    about = "Kojo: a universal, vendor-free software factory. Every failure prints one exact FIX line."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

/// Owner-only guard commands. The agent's text check denies every `kojo guard` it runs.
#[derive(Subcommand)]
enum GuardAction {
    /// Clear this repo's guard lock after reviewing the change: removes the repo's record, which
    /// the next step rebuilds from HEAD. Needs a terminal on stdin and stderr.
    Reset {
        /// The repo to clear (default: the current folder's repo).
        #[arg(long, default_value = ".", conflicts_with = "all")]
        repo: PathBuf,
        /// Clear every repo's record in the state folder.
        #[arg(long)]
        all: bool,
        /// Also accept origin staging at this commit as the reviewed base for every checkout of
        /// the repo. Prints the protected commits it holds first. Owner only.
        #[arg(long, value_name = "SHA", conflicts_with = "all")]
        accept_staging: Option<String>,
        /// Each protected commit on origin staging the owner reviewed and accepts (repeat it per
        /// commit): the guard cannot prove an agent did not push one, so each is named.
        #[arg(
            long = "accept-commit",
            value_name = "SHA",
            requires = "accept_staging"
        )]
        accept_commit: Vec<String>,
        /// With no reviewed base yet (a first start), the one commit below origin staging up to
        /// which the owner reviewed the history; only later protected commits need --accept-commit.
        #[arg(
            long = "accept-through",
            value_name = "SHA",
            requires = "accept_staging"
        )]
        accept_through: Option<String>,
        /// After a wiped or blind start, with --accept-commit=<origin staging>: also take the
        /// protected commits from before that start, which the refusal listed in full. Owner only.
        #[arg(long = "accept-wiped-history", requires = "accept_staging")]
        accept_wiped_history: bool,
    },
}

#[derive(Subcommand)]
enum Cmd {
    /// Onboard a repo: detect, ask up to 9 questions (7, plus the tracker team key and URL when a tracker is chosen), write kojo.json (never overwrites).
    Init(init::InitArgs),
    /// Check that the repo, kojo.json, adapters, guard and skills are ready.
    Doctor {
        #[arg(long)]
        repo_root: Option<PathBuf>,
        #[arg(long)]
        json: bool,
        /// Preflight one station: what it can and cannot reach (repo, tracker, CI, preview, queue).
        #[arg(long)]
        station: Option<String>,
    },
    /// Self-contained station instructions for channels that cannot read the repo.
    Station {
        #[command(subcommand)]
        what: StationWhat,
    },
    /// Portable routine specs and their runtime forms (cron, claude-code, grok-bot, github-actions).
    Routines {
        #[command(subcommand)]
        what: RoutinesWhat,
    },
    /// Stdio MCP server: doctor, preflight, guard_check, card_status, handoff (read-only tools).
    Mcp {
        #[arg(long)]
        repo_root: Option<PathBuf>,
    },
    /// Validate kojo.json (schema, invariants, adapters; paths with --repo-root).
    Config {
        path: Option<PathBuf>,
        #[arg(long)]
        repo_root: Option<PathBuf>,
        #[arg(long)]
        print_effective: bool,
    },
    /// The instruction files that apply to this repo, as pointers.
    Context {
        #[command(subcommand)]
        what: ContextWhat,
    },
    /// Run one deterministic gate. Fixed exit codes, FIX lines on failure.
    Check(CheckArgs),
    /// PreToolUse hook: reads hook JSON on stdin, answers allow, ask or deny, and snapshots
    /// the protected paths. With --post (PostToolUse): restores any protected path the command
    /// changed and blocks (exit 2).
    Guard {
        /// Check the binary against its pinned <exe>.sha256.
        #[arg(long)]
        verify: bool,
        /// The after-command check (PostToolUse hook).
        #[arg(long)]
        post: bool,
        /// Set by the hook commands kojo init writes: the repo's own hook ran this, so a repo
        /// that no longer looks managed is tampering.
        #[arg(long)]
        wired: bool,
        /// The repo this hook serves (written by kojo init for runtimes that do not say it):
        /// a step from a folder outside any git repo is checked as this repo's step.
        #[arg(long)]
        root: Option<PathBuf>,
        #[command(subcommand)]
        action: Option<GuardAction>,
    },
    /// Rehearse one card locally: temp clone, synthetic branch, 1-line note, every core gate. No push, no merge.
    Try {
        #[arg(long)]
        repo_root: Option<PathBuf>,
        #[arg(long)]
        json: bool,
        /// Keep the temp clone for debugging (default: always removed).
        #[arg(long)]
        keep: bool,
        /// Print the plan without creating anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Validate the Kojo marketplace: manifests, plugin layout, frontmatter, hook scripts,
    /// em dashes and likely secrets. 0 clean, 1 errors.
    Validate {
        /// Marketplace root (default: the git top level).
        root: Option<PathBuf>,
    },
    /// Lint Kojo content. Shellcheck is required (no quiet fallback).
    Lint {
        #[command(subcommand)]
        what: LintWhat,
    },
    /// Runtime adapter for cmux: reads one {"slot":"runtime","op":"dispatch","payload":StationJob}
    /// on stdin, starts a fresh acpmux session for it, answers {"ok":true,"result":"<session>"}.
    CmuxRuntime {
        #[arg(long)]
        repo_root: Option<PathBuf>,
        /// Print the plan (session, profile, policy, worktree, command, prompt); start nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Per-run scratch folders on this machine: run steps in them, then reap their processes and delete them.
    Sandbox {
        #[command(subcommand)]
        what: sandbox::SandboxWhat,
    },
    /// Install hash-pinned skills for a runtime.
    Install {
        #[arg(long, required_unless_present_any = ["verify", "write_lock"])]
        harness: Option<String>,
        #[arg(long)]
        target: Option<PathBuf>,
        /// Skills plugin folder (skills/, skills.lock.json). Default: found from the current dir.
        #[arg(long)]
        source: Option<PathBuf>,
        #[arg(long)]
        dry_run: bool,
        /// Only verify skills.lock.json against the skills folder.
        #[arg(long)]
        verify: bool,
        /// Owner only, after a reviewed skill change: re-pin skills.lock.json.
        #[arg(long, conflicts_with_all = ["verify", "harness"])]
        write_lock: bool,
    },
}

#[derive(Subcommand)]
enum ContextWhat {
    /// List instruction files at the merge-base (path, SHA, scope) with one digest. Read-only.
    /// 0 ok, 1 missing pointer or dropped required doc, 3 unknown.
    Compile {
        #[arg(long)]
        repo_root: Option<PathBuf>,
        /// Base ref (default: the one the gates use).
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum StationWhat {
    /// List the stations.
    List,
    /// Print one station's instructions block, placeholders filled from kojo.json when present.
    Print {
        name: String,
        #[arg(long)]
        repo_root: Option<PathBuf>,
    },
    /// Print the model a station runs, from kojo.json or the built-in default. Exit 1 if banned.
    Model {
        station: String,
        /// complex-backend, complex-ui, deep-debugging or fast-scoped.
        #[arg(long)]
        use_case: Option<String>,
        #[arg(long)]
        repo_root: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum RoutinesWhat {
    /// List the routine specs.
    List,
    /// Print ready-to-paste forms for one runtime: cron, claude-code, grok-bot, github-actions.
    Print {
        runtime: String,
        #[arg(long)]
        repo_root: Option<PathBuf>,
    },
    /// Print one routine's prompt with kojo.json values filled in (cron lines pipe this).
    Prompt {
        name: String,
        #[arg(long)]
        repo_root: Option<PathBuf>,
    },
    /// Write the forms under .kojo/routines/<runtime>/ (files only; nothing is scheduled or pushed).
    Install {
        runtime: String,
        #[arg(long)]
        repo_root: Option<PathBuf>,
        /// Overwrite a form that was edited by hand (without it, such a file stops the install).
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum LintWhat {
    /// Skill shape, safety, references, lock, harness menus, guard pin, shell scripts. 0 clean, 1 errors.
    Skills {
        #[arg(long)]
        root: Option<PathBuf>,
        /// A second copy of skills/ that must match byte for byte (INDEX.md allowed).
        #[arg(long)]
        mirror: Option<PathBuf>,
        /// Path to shellcheck (default: PATH). Missing shellcheck is an error.
        #[arg(long)]
        shellcheck: Option<PathBuf>,
        #[arg(long)]
        verbose: bool,
    },
}

#[derive(Args)]
struct CheckArgs {
    #[arg(long, global = true)]
    repo_root: Option<PathBuf>,
    /// Print the report as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    gate: Gate,
}

#[derive(Clone, Copy, ValueEnum)]
enum HashKind {
    Spec,
    Contract,
}

#[derive(Subcommand)]
enum Gate {
    /// Branch is <prefix><KEY>-<id>-<slug>. 0 ok, 1 invalid.
    BranchName {
        name: String,
        #[arg(long)]
        key: Option<String>,
    },
    /// Changed lines under the cap. 0 ok, 12 over.
    SliceSize {
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        cap: Option<u64>,
    },
    /// Tier 0 decided by code. 0 tier:0, 13 tier:1.
    Tier0 {
        #[arg(long)]
        base: Option<String>,
    },
    /// No new skips, suppressions, deleted tests, loosened thresholds. 0 ok, 21 worse.
    Ratchet {
        #[arg(long)]
        base: Option<String>,
    },
    /// Design tokens and forbidden patterns in added lines. 0 ok, 19 findings.
    Tokens {
        #[arg(long)]
        base: Option<String>,
    },
    /// No file in the branch diff is a protected path (CI workflows, hooks, kojo.json...). 0 ok, 22 touched.
    ProtectedPaths {
        #[arg(long)]
        base: Option<String>,
    },
    /// Changed files inside allowed paths, outside protected paths. 0 ok, 15 drift.
    Scope {
        #[arg(long)]
        spec: Option<PathBuf>,
        #[arg(long)]
        allowed: Vec<String>,
        #[arg(long)]
        base: Option<String>,
    },
    /// Daily proactive card cap per station. 0 under, 16 at cap.
    Cap {
        #[arg(long)]
        station: String,
        #[arg(long)]
        state: PathBuf,
        #[arg(long)]
        cap: Option<u64>,
        #[arg(long)]
        record: bool,
        #[arg(long)]
        card: Option<String>,
        /// YYYY-MM-DD (default: today).
        #[arg(long)]
        date: Option<String>,
        /// Day boundary offset like +05:30 (default: local time).
        #[arg(long)]
        utc_offset: Option<String>,
    },
    /// At most planning.maxInitiativePrs vertical PRs per initiative. 0 ok, 16 over the cap.
    BundleCap {
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        prs: u64,
        /// A lower limit for this initiative. It cannot raise the configured one.
        #[arg(long)]
        cap: Option<u64>,
    },
    /// HEAD contains the latest base tip. 0 fresh, 10 stale.
    Fresh {
        #[arg(long)]
        base: Option<String>,
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long)]
        no_fetch: bool,
    },
    /// sha256 of a frozen spec body or criteria contract. 0, 1 on missing markers.
    #[command(alias = "hashes")]
    Hash {
        #[arg(value_enum)]
        kind: HashKind,
        file: PathBuf,
    },
    /// Same failure on the same SHA is sent once. 0 new, 20 seen.
    Failsig {
        #[arg(long)]
        card: String,
        #[arg(long)]
        sha: String,
        #[arg(long)]
        check: String,
        #[arg(long)]
        status: String,
        #[arg(long)]
        log: Option<PathBuf>,
        #[arg(long)]
        state: Option<PathBuf>,
        #[arg(long)]
        record: bool,
    },
    /// PR body has every required part. 0 ok, 14 missing.
    PrBody {
        file: PathBuf,
        #[arg(long)]
        docs: bool,
        #[arg(long, default_value_t = 40)]
        max_lines: usize,
    },
    /// Ready for the owner, from a normalized PR snapshot (vcs adapter JSON). 0 ready, 1 not, 3 unknown.
    Ready {
        /// PrSnapshot JSON file, or - for stdin (what the edge passes).
        #[arg(long, required_unless_present = "pr", conflicts_with = "pr")]
        snapshot: Option<PathBuf>,
        /// GitHub PR number: build the snapshot with the gh CLI (manual mode, no edge).
        #[arg(long)]
        pr: Option<u64>,
        #[arg(long)]
        sha: String,
        #[arg(long)]
        base: Option<String>,
        #[arg(long, default_value = "kojo:stop")]
        stop_label: String,
        #[arg(long)]
        critic_sha: Option<String>,
        #[arg(long)]
        witness_sha: Option<String>,
        #[arg(long)]
        sentinel_sha: Option<String>,
        /// The card carries a security or migration flag (Sentinel required). Additive:
        /// a flag:* label on the PR also requires Sentinel.
        #[arg(long)]
        flagged: bool,
        /// GateVerdict JSON (an array, or {"verdicts": [...]}). Critic and Witness, and
        /// Sentinel when flagged, each need a PASS verdict on --sha.
        #[arg(long)]
        verdicts: Option<PathBuf>,
    },
}

/// --repo-root, else the git top level of the current dir, else the current dir.
pub fn resolve_root(given: Option<&Path>) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    match given {
        Some(p) => std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()),
        None => kojo_core::git::toplevel(&cwd).unwrap_or(cwd),
    }
}

fn emit(r: &Report, json: bool) -> i32 {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&r.to_json()).unwrap_or_default()
        );
    } else {
        print!("{}", r.text());
    }
    r.code
}

fn read_snapshot(p: &Path) -> Result<kojo_core::protocol::PrSnapshot, String> {
    let text = if p == Path::new("-") {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| e.to_string())?;
        s
    } else {
        std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?
    };
    serde_json::from_str(&text).map_err(|e| format!("snapshot is not a PrSnapshot: {e}"))
}

fn read_verdicts(p: &Path) -> Result<Vec<kojo_core::protocol::GateVerdict>, String> {
    let text =
        std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("verdicts are not JSON: {e}"))?;
    let list = v.get("verdicts").cloned().unwrap_or(v);
    serde_json::from_value(list).map_err(|e| format!("verdicts are not GateVerdicts: {e}"))
}

fn run_check(a: CheckArgs) -> i32 {
    let root = resolve_root(a.repo_root.as_deref());
    let gate_base = match &a.gate {
        Gate::SliceSize { base, .. }
        | Gate::Tier0 { base }
        | Gate::Ratchet { base }
        | Gate::Tokens { base }
        | Gate::ProtectedPaths { base }
        | Gate::Scope { base, .. } => base.clone(),
        _ => None,
    };
    let ctx = Ctx::for_base(&root, gate_base.as_deref());
    let r = match a.gate {
        Gate::BranchName { name, key } => gates::branch_name(&ctx, &name, key.as_deref()),
        Gate::SliceSize { base, cap } => gates::slice_size(&ctx, base.as_deref(), cap),
        Gate::Tier0 { base } => gates::tier0(&ctx, base.as_deref()),
        Gate::Ratchet { base } => gates::ratchet(&ctx, base.as_deref()),
        Gate::Tokens { base } => gates::tokens(&ctx, base.as_deref()),
        Gate::ProtectedPaths { base } => gates::protected_paths(&ctx, base.as_deref()),
        Gate::Scope {
            spec,
            allowed,
            base,
        } => gates::scope(&ctx, spec.as_deref(), &allowed, base.as_deref()),
        Gate::BundleCap { prs, cap } => gates::bundle_cap(&ctx, prs, cap),
        Gate::Cap {
            station,
            state,
            cap,
            record,
            card,
            date,
            utc_offset,
        } => {
            let date = match (date, utc_offset) {
                (Some(d), _) => Some(d),
                (None, Some(o)) => match gates::today(Some(&o)) {
                    Ok(d) => Some(d),
                    Err(e) => {
                        let mut r = Report::new();
                        r.out(format!("CAP   unknown: {e}"));
                        r.fix("pass --utc-offset like +05:30, or --date YYYY-MM-DD");
                        return emit(&r.done(gates::EXIT_CAP), a.json);
                    }
                },
                _ => None,
            };
            gates::cap(
                &ctx,
                &gates::CapArgs {
                    station: &station,
                    state: &state,
                    cap,
                    record,
                    card: card.as_deref(),
                    date,
                },
            )
        }
        Gate::Fresh {
            base,
            remote,
            no_fetch,
        } => gates::fresh(&ctx, base.as_deref(), &remote, no_fetch),
        Gate::Hash { kind, file } => gates::hash(
            match kind {
                HashKind::Spec => "spec",
                HashKind::Contract => "contract",
            },
            &file,
        ),
        Gate::Failsig {
            card,
            sha,
            check,
            status,
            log,
            state,
            record,
        } => gates::failsig(&gates::FailsigArgs {
            card: &card,
            sha: &sha,
            check: &check,
            status: &status,
            log: log.as_deref(),
            state: state.as_deref(),
            record,
        }),
        Gate::PrBody {
            file,
            docs,
            max_lines,
        } => gates::pr_body(&file, docs, max_lines),
        Gate::Ready {
            snapshot,
            pr,
            sha,
            base,
            stop_label,
            critic_sha,
            witness_sha,
            sentinel_sha,
            flagged,
            verdicts,
        } => {
            let base = base.unwrap_or_else(|| ctx.base_name());
            let verdicts = match verdicts.as_deref().map(read_verdicts).transpose() {
                Ok(v) => v.unwrap_or_default(),
                Err(e) => {
                    let mut r = Report::new();
                    r.out(format!("UNKNOWN {e}. Unknown counts as not ready."));
                    r.fix("pass the recorded gate verdicts as JSON with --verdicts <file>");
                    return emit(&r.done(3), a.json);
                }
            };
            let snap = match (pr, snapshot) {
                (Some(n), _) => gh::pr_snapshot(&ctx.root, n, &base, &sha),
                (None, Some(p)) => read_snapshot(&p),
                (None, None) => Err("pass --pr N or --snapshot FILE".into()),
            };
            let mut r = gates::ready(
                snap,
                &gates::ReadyArgs {
                    sha: &sha,
                    base: &base,
                    stop_label: &stop_label,
                    critic_sha: critic_sha.as_deref(),
                    witness_sha: witness_sha.as_deref(),
                    sentinel_sha: sentinel_sha.as_deref(),
                    flagged,
                    verdicts: &verdicts,
                    vendor: gates::VendorRule::from_config(ctx.cfg.as_ref().map(|c| &c.raw)),
                },
            );
            let parallel = ctx.cfg.as_ref().is_none_or(|c| c.parallel_review_with_ci());
            if r.code != 0 && parallel {
                r.out("NOTE  reviews may run while CI runs; every CI check must still pass before merge");
            }
            r
        }
    };
    emit(&r, a.json)
}

fn run_guard_reset(
    repo: &std::path::Path,
    all: bool,
    accept: Option<&str>,
    named: &[String],
    through: Option<&str>,
    wiped_ok: bool,
) -> i32 {
    use std::io::IsTerminal;
    // Round 33 (N160): setsid, nohup and script keep the agent's variables.
    let agent = kojo_core::post_guard::agent_env_here();
    if !agent.is_empty() {
        eprintln!("kojo guard reset: refused. It runs with an agent's variables ({}), so an agent started it (even through setsid, nohup or script). FIX: run kojo guard reset --repo . from your own terminal", agent.join(", "));
        return 2;
    }
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        eprintln!("kojo guard reset: refused. Only the owner runs it, from their own terminal. FIX: review the change, then run it yourself");
        return 2;
    }
    if all {
        return match kojo_core::post_guard::reset_all(&kojo_core::post_guard::state_root()) {
            Ok(n) => {
                println!("kojo guard reset --all: cleared the records of {n} repo(s). Each repo's next step runs and records the state it finds");
                0
            }
            Err(e) => {
                eprintln!("kojo guard reset --all: {e}");
                1
            }
        };
    }
    let Some(root) = kojo_core::git::toplevel(repo) else {
        eprintln!(
            "kojo guard reset: {} is not inside a git repo",
            repo.display()
        );
        return 1;
    };
    let state = kojo_core::post_guard::state_root();
    // Round 39 (L4): a reset that would be refused says so before any commit list.
    if let Some(why) = kojo_core::post_guard::reset_refusal(&state, &root) {
        eprintln!("kojo guard reset: {why}");
        return 1;
    }
    if let Some(sha) = accept {
        match kojo_core::post_guard::staging_to_accept_full(
            &state, &root, sha, named, through, wiped_ok,
        ) {
            Ok(list) if list.is_empty() => {
                println!("kojo guard reset --accept-staging: origin staging at {sha} holds no protected commits beyond the last recorded base")
            }
            Ok(list) => {
                println!("kojo guard reset --accept-staging: origin staging at {sha} holds these protected commits beyond the last recorded base:");
                for l in list {
                    println!("  {l}");
                }
            }
            Err(e) => {
                eprintln!("kojo guard reset --accept-staging: {e}");
                return 1;
            }
        }
    }
    // Round 38 (N232): unsigned "pushed" lines no signed list has are dropped and listed.
    let dropped = kojo_core::post_guard::reset_unsigned_pushed(&state, &root);
    if !dropped.is_empty() {
        println!("kojo guard reset: the git-folder marker was not signed, so these \"pushed\" lines no signed list has are dropped:");
        for p in &dropped {
            println!("  {p}");
        }
    }
    match kojo_core::post_guard::reset_repo_accepting_full(
        &state, &root, accept, named, through, wiped_ok,
    ) {
        Ok(true) => {
            println!("kojo guard reset: cleared (or, in a newly wired repo, started) the guard's record for {}. The next step runs and records the state it finds", root.display());
            0
        }
        Ok(false) => {
            println!(
                "kojo guard reset: {} is not a repo kojo manages (no kojo guard hook, kojo.json, record or marker); nothing written",
                root.display()
            );
            0
        }
        Err(e) => {
            eprintln!("kojo guard reset: {e}");
            1
        }
    }
}

fn run_guard(verify: bool, post: bool, wired: bool, root_flag: Option<PathBuf>) -> i32 {
    let exe = std::env::current_exe().ok();
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let top = kojo_core::git::toplevel(&here);
    let tamper = exe
        .as_deref()
        .map(|e| guard::tamper_state(e, top.as_deref()))
        .unwrap_or(guard::Tamper::Missing);
    if verify {
        println!("kojo-guard: {}", tamper.name());
        if tamper == guard::Tamper::Ok {
            return 0;
        }
        eprintln!(
            "FIX: kojo init in this repo (wires the hooks and MCP entry, pinned to this binary)"
        );
        return 3;
    }
    guard::install_panic_hook();
    let mut raw = String::new();
    if std::io::stdin().read_to_string(&mut raw).is_err() {
        let d = guard::unreadable_input();
        println!("{}", d.to_json());
        return d.exit_code();
    }
    // A git that no longer matches its pin finds no repo, so every check below would see
    // nothing. Refuse the step (the after step refuses too, further down).
    if !post {
        if let Some(msg) = kojo_core::git::pin_mismatch() {
            let d = guard::deny_with(&msg);
            eprintln!("{msg}");
            println!("{}", d.to_json());
            return d.exit_code();
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let git_root = kojo_core::git::toplevel(&cwd);
    let root = git_root.clone();
    // Round 26 (N75), round 27 (S1): with the hook kojo init writes, git's own toplevel is kept
    // when it is managed or a linked worktree of a managed repo; only a plain nested repo, a
    // submodule or a plain folder inside a managed repo is guarded as that managed repo's step.
    // Round 27 (N90): outside any git repo, the project folder the runtime names (its adapter's
    // variable) or the hook's --root decides which managed repo the step belongs to.
    let project = root_flag
        .filter(|p| p.is_absolute())
        .or_else(kojo_core::adapters::hook_project_dir);
    let root = if wired {
        kojo_core::post_guard::hook_root(&cwd, root.as_deref(), project.as_deref())
    } else {
        root
    };
    // Round 29 (S3): when the runtime's project (or --root) is a different managed repo, the
    // step is snapshotted and after-checked in both.
    let second = if wired {
        kojo_core::post_guard::second_root(root.as_deref(), project.as_deref())
    } else {
        None
    };
    if post {
        let blocked = |msg: &str| {
            let a = kojo_core::post_guard::After::problem(msg);
            eprintln!("{}", a.message());
            println!("{}", a.to_json());
            a.exit_code()
        };
        if raw.trim().is_empty() {
            return blocked("the hook input is empty, so the step cannot be checked");
        }
        if let Some(msg) = kojo_core::git::pin_mismatch() {
            return blocked(msg.trim_end_matches('.'));
        }
        // Outside any git repo the --wired check is all there is. Inside one, the after-check
        // runs first (it puts back what the step changed, CI files included), then the --wired
        // check (round 25, N65).
        if wired && git_root.is_none() {
            if let Some(msg) = kojo_core::post_guard::wired_gap(&cwd, None) {
                return blocked(&msg);
            }
        }
        let Some(root) = root else {
            let git_runs = kojo_core::git::command(None)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success());
            if !git_runs {
                return blocked(
                    "git is not installed or does not run, so protected paths cannot be checked. The owner runs kojo init.",
                );
            }
            println!("{}", serde_json::json!({"continue": true}));
            return 0;
        };
        let mut a = kojo_core::post_guard::check(&raw, &root);
        if let Some(s) = second.as_deref() {
            let b = kojo_core::post_guard::check(&raw, s);
            a.changed.extend(b.changed);
            a.restored.extend(b.restored);
            a.problems.extend(b.problems);
            a.warnings.extend(b.warnings);
        }
        if wired {
            if let Some(msg) = kojo_core::post_guard::wired_gap(&cwd, git_root.as_deref()) {
                a.problems.push(msg);
            }
        }
        for w in &a.warnings {
            eprintln!("kojo guard: warning: {w}");
        }
        if !a.clean() {
            eprintln!("{}", a.message());
        }
        println!("{}", a.to_json());
        return a.exit_code();
    }
    if wired {
        if let Some(msg) = kojo_core::post_guard::wired_gap(&cwd, git_root.as_deref()) {
            let d = guard::deny_with(&msg);
            eprintln!("{msg}");
            println!("{}", d.to_json());
            return d.exit_code();
        }
    }
    // Round 28 (M1): git aimed at another repo kojo guards (-C, --git-dir, --work-tree) is refused.
    if let Some(msg) = kojo_core::post_guard::foreign_git_target(&raw, &cwd, root.as_deref()) {
        let d = guard::deny_with(&msg);
        eprintln!("{msg}");
        println!("{}", d.to_json());
        return d.exit_code();
    }
    // Round 29 (N108): when git's own toplevel is outside the project, the text checks run
    // against that repo (its tracked scripts, its relative paths); the project's text verdict is
    // kept only when it is a deny. The after-check stays the project's.
    let outside = git_root
        .as_deref()
        .filter(|g| root.as_deref().is_some_and(|r| !g.starts_with(r)));
    let mut d = guard::decide(&raw, outside.or(root.as_deref()), tamper);
    if outside.is_some() {
        let p = guard::decide(&raw, root.as_deref(), tamper);
        if p.permission == guard::Permission::Deny {
            d = d.stronger(true, p.reason.as_deref().unwrap_or_default());
        }
    }
    for r in root.as_deref().into_iter().chain(second.as_deref()) {
        if d.permission != guard::Permission::Deny {
            if let Some((deny, why)) =
                kojo_core::post_guard::before(&raw, r, d.permission == guard::Permission::Ask)
            {
                d = d.stronger(deny, &why);
            }
        }
    }
    if let Some(reason) = &d.reason {
        eprintln!("{reason}");
    }
    println!("{}", d.to_json());
    d.exit_code()
}

fn run_try(root: &Path, json: bool, keep: bool, dry_run: bool) -> i32 {
    let opts = kojo_core::try_run::TryOpts {
        root: root.to_path_buf(),
        keep,
        dry_run,
        exe: std::env::current_exe().ok(),
    };
    let o = kojo_core::try_run::run(&opts, &doctor::try_step);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&o.to_json()).unwrap_or_default()
        );
    } else {
        print!("{}", o.text());
    }
    o.code
}

fn run_install(
    harness: Option<String>,
    target: Option<PathBuf>,
    source: Option<PathBuf>,
    dry_run: bool,
    verify: bool,
    write_lock: bool,
) -> i32 {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let plugin = match source {
        Some(s) => Some(install::Plugin { root: s }),
        None => install::find_plugin(&cwd),
    };
    let Some(plugin) = plugin else {
        let mut r = Report::new();
        r.out("STOP  no skills plugin found (skills/ and skills.lock.json)");
        r.fix("pass --source <plugin dir> or set KOJO_PLUGIN_DIR");
        return emit(&r.done(2), false);
    };
    if write_lock {
        return emit(&install::write_lock(&plugin), false);
    }
    if verify {
        return emit(&install::verify(&plugin), false);
    }
    let h = harness.unwrap_or_default();
    let known = install::HARNESSES.contains(&h.as_str())
        || kojo_core::adapters::find(kojo_core::adapters::Slot::Runtime, &h).is_some();
    if !known {
        let mut r = Report::new();
        r.out(format!("STOP  unknown harness {h}"));
        r.fix(format!(
            "use one of {} (or custom with --target)",
            install::HARNESSES.join(", ")
        ));
        return emit(&r.done(2), false);
    }
    let code = emit(
        &install::install(&plugin, &h, target.as_deref(), dry_run),
        false,
    );
    if dry_run {
        return code;
    }
    // Skills alone leave the guard unwired; wire both steps in the repo this runs in.
    // Only a Kojo-ready repo (kojo.json at its root) is wired; kojo init wires the rest.
    let ready = kojo_core::git::toplevel(&cwd).filter(|t| t.join(kojo_core::CONFIG_NAME).is_file());
    match ready.map(|t| kojo_core::hooks::wire(&t, &kojo_core::hooks::Runtimes::for_repo(&t))) {
        Some(Ok(c)) if !c.is_empty() => {
            eprintln!(
                "WIRED kojo guard (before) and kojo guard --post (after) in {}",
                c.join(", ")
            );
            code
        }
        Some(Err(e)) => {
            eprintln!("ERROR hooks: {e}");
            eprintln!("FIX: wire PreToolUse kojo guard and PostToolUse kojo guard --post by hand, then run kojo doctor");
            code.max(1)
        }
        _ => code,
    }
}

fn cfg_value(root: &Path) -> Option<serde_json::Value> {
    config::load(root).ok().map(|c| c.raw)
}

fn run_cmux_runtime(repo_root: Option<&Path>, dry_run: bool) -> i32 {
    use kojo_core::cmux;
    let reply = |r: Result<serde_json::Value, String>| match r {
        Ok(v) => {
            println!("{}", serde_json::json!({"ok": true, "result": v}));
            0
        }
        Err(e) => {
            println!("{}", serde_json::json!({"ok": false, "error": e}));
            eprintln!("ERROR {e}");
            1
        }
    };
    let root = resolve_root(repo_root);
    let go = || -> Result<serde_json::Value, String> {
        let mut input = String::new();
        std::io::stdin()
            .read_to_string(&mut input)
            .map_err(|e| e.to_string())?;
        let req: serde_json::Value =
            serde_json::from_str(&input).map_err(|e| format!("request is not JSON: {e}"))?;
        if req.get("op").and_then(|v| v.as_str()) != Some("dispatch") {
            return Err("the cmux runtime only answers op dispatch".into());
        }
        let job: kojo_core::adapters::StationJob =
            serde_json::from_value(req.get("payload").cloned().unwrap_or_default())
                .map_err(|e| format!("payload is not a StationJob: {e}"))?;
        let cfg = cfg_value(&root).ok_or("no kojo.json here: run kojo init first")?;
        let s = |p: &str, d: &str| {
            cfg.pointer(p)
                .and_then(|v| v.as_str())
                .unwrap_or(d)
                .to_string()
        };
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let ctx = cmux::Ctx {
            repo_root: root.clone(),
            app_repo: s("/repo/name", ""),
            base: s("/repo/defaultBaseBranch", "staging"),
            prefix: s("/repo/branchPrefix", "kojo/"),
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or("HOME is not set")?,
            opts: cmux::Opts::from(cfg.pointer("/adapters/runtime/options"), &env),
        };
        let run = cmux::station_run(&job.station)
            .ok_or_else(|| format!("station {} is not dispatched on cmux", job.station))?;
        let known = cmux::known_profiles();
        let profile = cmux::profile(&job.station, &run, &ctx.opts, &env, &|p| {
            known.iter().any(|k| k == p)
        })?;
        let instructions = kojo_core::stations::print(&job.station, Some(&cfg)).unwrap_or_default();
        let card = std::fs::read_to_string(cmux::card_path(&ctx, &job.work_item_id)).ok();
        let plan = cmux::plan(&job, &ctx, &instructions, card.as_deref(), profile)?;
        if dry_run {
            return Ok(cmux::plan_json(&plan, &job));
        }
        cmux::execute(&plan, &job, &ctx).map(serde_json::Value::from)
    };
    reply(go())
}

fn run_station(what: StationWhat) -> i32 {
    use kojo_core::station_models::{resolve_model, ResolvedModel};
    match what {
        StationWhat::List => {
            for n in kojo_core::stations::names() {
                println!("{n}");
            }
            0
        }
        StationWhat::Model {
            station,
            use_case,
            repo_root,
        } => {
            let root = resolve_root(repo_root.as_deref());
            // A config that is there but cannot be read must not pass for "no config".
            let cfg = match config::load(&root) {
                Ok(c) => Some(c.raw),
                Err(r) if root.join(kojo_core::CONFIG_NAME).exists() => return emit(&r, false),
                Err(_) => None,
            };
            match resolve_model(cfg.as_ref(), &station, use_case.as_deref()) {
                Ok(m @ ResolvedModel { .. }) => {
                    println!("{}", m.model);
                    eprintln!("{}", serde_json::json!(m));
                    0
                }
                Err(e) => {
                    eprintln!("ERROR {e}");
                    eprintln!("FIX: name one of {}, and set an allowed model for it under stations in kojo.json", kojo_core::stations::names().join(", "));
                    1
                }
            }
        }
        StationWhat::Print { name, repo_root } => {
            let cfg = cfg_value(&resolve_root(repo_root.as_deref()));
            match kojo_core::stations::print(&name, cfg.as_ref()) {
                Some(t) => {
                    print!("{t}");
                    0
                }
                None => {
                    eprintln!("ERROR unknown station {name}");
                    eprintln!(
                        "FIX: use one of {}",
                        kojo_core::stations::names().join(", ")
                    );
                    2
                }
            }
        }
    }
}

fn run_routines(what: RoutinesWhat) -> i32 {
    use kojo_core::routines;
    match what {
        RoutinesWhat::List => {
            for r in routines::all() {
                println!(
                    "{:<24} {:<9} {:<14} needs {}",
                    r.name,
                    r.station,
                    r.trigger.schedule,
                    r.needs.join(", ")
                );
            }
            0
        }
        RoutinesWhat::Print { runtime, repo_root } => {
            let cfg = cfg_value(&resolve_root(repo_root.as_deref()));
            match routines::print(&runtime, cfg.as_ref()) {
                Ok(t) => {
                    print!("{t}");
                    0
                }
                Err(e) => {
                    eprintln!("ERROR {e}");
                    2
                }
            }
        }
        RoutinesWhat::Prompt { name, repo_root } => {
            let cfg = cfg_value(&resolve_root(repo_root.as_deref()));
            match routines::find(&name) {
                Some(r) => {
                    let (t, left) = routines::fill(&r.prompt, cfg.as_ref());
                    println!("{t}");
                    if !left.is_empty() {
                        eprintln!(
                            "WARN unfilled placeholders: {} (run inside a repo with kojo.json)",
                            left.join(", ")
                        );
                    }
                    0
                }
                None => {
                    eprintln!("ERROR unknown routine {name}");
                    eprintln!("FIX: kojo routines list");
                    2
                }
            }
        }
        RoutinesWhat::Install {
            runtime,
            repo_root,
            force,
        } => {
            let root = resolve_root(repo_root.as_deref());
            let cfg = cfg_value(&root);
            match routines::install(&root, &runtime, cfg.as_ref(), force) {
                Ok(paths) => {
                    for p in &paths {
                        println!("WROTE {}", p.strip_prefix(&root).unwrap_or(p).display());
                    }
                    if runtime == "github-actions" {
                        println!("note  workflows are files only; review them and move them to .github/workflows/ yourself. Kojo never pushes a workflow.");
                    }
                    0
                }
                Err(e) => {
                    eprintln!("ERROR {e}");
                    1
                }
            }
        }
    }
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.cmd {
        Cmd::Init(a) => init::run(a),
        Cmd::Doctor {
            repo_root,
            json,
            station,
        } => {
            let root = resolve_root(repo_root.as_deref());
            match station {
                Some(s) => doctor::run_station(&root, &s, json),
                None => doctor::run(&root, json),
            }
        }
        Cmd::Station { what } => run_station(what),
        Cmd::Routines { what } => run_routines(what),
        Cmd::Mcp { repo_root } => mcp::run(&resolve_root(repo_root.as_deref())),
        Cmd::Config {
            path,
            repo_root,
            print_effective,
        } => {
            let root = repo_root.as_deref().map(|r| resolve_root(Some(r)));
            let path = path.unwrap_or_else(|| {
                root.clone()
                    .unwrap_or_else(|| resolve_root(None))
                    .join(kojo_core::CONFIG_NAME)
            });
            emit(&config::run(&path, root.as_deref(), print_effective), false)
        }
        Cmd::Context { what } => {
            let ContextWhat::Compile {
                repo_root,
                base,
                json,
            } = what;
            let root = resolve_root(repo_root.as_deref());
            let c = kojo_core::context::compile(&root, base.as_deref());
            match json {
                true => println!("{:#}", c.to_json()),
                false => print!("{}", c.report.text()),
            }
            c.report.code
        }
        Cmd::Check(a) => run_check(a),
        Cmd::Validate { root } => {
            let r = kojo_core::lint::validate(&resolve_root(root.as_deref()));
            print!("{}", r.text(kojo_core::lint::VALIDATE_OK));
            r.code()
        }
        Cmd::Lint {
            what:
                LintWhat::Skills {
                    root,
                    mirror,
                    shellcheck,
                    verbose,
                },
        } => {
            let r = kojo_core::lint::lint_skills(&kojo_core::lint::SkillLintOpts {
                root: resolve_root(root.as_deref()),
                mirror,
                shellcheck,
                verbose,
            });
            print!("{}", r.text(kojo_core::lint::LINT_OK));
            r.code()
        }
        Cmd::Guard {
            action:
                Some(GuardAction::Reset {
                    repo,
                    all,
                    accept_staging,
                    accept_commit,
                    accept_through,
                    accept_wiped_history,
                }),
            ..
        } => run_guard_reset(
            &repo,
            all,
            accept_staging.as_deref(),
            &accept_commit,
            accept_through.as_deref(),
            accept_wiped_history,
        ),
        Cmd::Guard {
            verify,
            post,
            wired,
            root,
            ..
        } => run_guard(verify, post, wired, root),
        Cmd::Try {
            repo_root,
            json,
            keep,
            dry_run,
        } => run_try(&resolve_root(repo_root.as_deref()), json, keep, dry_run),
        Cmd::CmuxRuntime { repo_root, dry_run } => run_cmux_runtime(repo_root.as_deref(), dry_run),
        Cmd::Sandbox { what } => sandbox::run(what),
        Cmd::Install {
            harness,
            target,
            source,
            dry_run,
            verify,
            write_lock,
        } => run_install(harness, target, source, dry_run, verify, write_lock),
    };
    std::process::exit(code);
}
