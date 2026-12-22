//! The cmux runtime: each StationJob becomes one fresh acpmux session, shown as a cmux agent chat.
//!
//! The acpmux daemon enforces each station's permission policy (`review` denies every write),
//! not the prompt. Each session gets its GitHub identity from a cmux harness profile
//! keyed by station bot (`cmux harness add claude-kojo-maker --example claude --env
//! GIT_AUTHOR_NAME=...` plus `cmux harness secret set claude-kojo-maker GH_TOKEN`): the token lives in the Keychain and the
//! profile's env, never in a prompt, in kojo.json or in this process. With no profile the session
//! runs on the plain harness and the owner's own `gh` sign-in.

use crate::adapters::StationJob;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How one station runs on cmux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StationRun {
    /// Base harness (a cmux harness id).
    pub harness: &'static str,
    /// acpmux permission policy.
    pub policy: &'static str,
    /// Writes code: gets its own worktree on a kojo/ branch off origin/<base>.
    pub writer: bool,
    /// Whose GitHub App (bot) it acts as: one of the six station bots (desk, spec, maker,
    /// critic, witness, recorder). Subagents act as the station that owns them.
    pub identity: &'static str,
}

/// The station table. Writers run on Claude Code, where kojo's guard hooks are wired; every other
/// vendor only runs read-only (`review`) stations, where the daemon denies writes anyway.
pub fn station_run(station: &str) -> Option<StationRun> {
    let r = |harness, policy, writer, identity| {
        Some(StationRun {
            harness,
            policy,
            writer,
            identity,
        })
    };
    match station {
        "maker" => r("claude", "approve-edits", true, "maker"),
        // Scribe and Foreman open PRs too, as the Maker bot (branch-only, from its fork).
        "scribe" | "foreman" => r("claude", "approve-edits", true, "maker"),
        "witness" => r("claude", "approve-reads", false, "witness"),
        "spec" => r("claude", "approve-reads", false, "spec"),
        "critic" => r("codex", "review", false, "critic"),
        "sentinel" => r("codex", "review", false, "critic"), // runs under Critic
        "inquiry" => r("codex", "review", false, "spec"),    // Spec's research subagent
        "recorder" => r("codex", "review", false, "recorder"),
        "watch" => r("codex", "review", false, "recorder"), // read-only monitor, files via Desk
        _ => None, // desk is the owner's own chat (Chief), never dispatched
    }
}

/// Options from `adapters.runtime.options` with env overrides. Names only, never secrets.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// station -> harness profile (overrides the `<harness>-kojo-<bot>` convention).
    pub profiles: Map<String, Value>,
    /// owner/name of the Maker bot's fork; PRs then come from that fork.
    pub maker_fork: Option<String>,
    /// cmux workspace whose first pane shows each new chat.
    pub workspace: Option<String>,
    /// Rehearsal (env KOJO_CMUX_REHEARSAL=1): writers commit locally and never push or open a PR.
    pub rehearsal: bool,
    pub cards_dir: Option<PathBuf>,
    pub worktrees_dir: Option<PathBuf>,
}

impl Opts {
    pub fn from(options: Option<&Value>, env: &dyn Fn(&str) -> Option<String>) -> Self {
        let o = options.and_then(Value::as_object);
        let s = |k: &str| {
            o.and_then(|o| o.get(k))
                .and_then(Value::as_str)
                .map(String::from)
        };
        Self {
            profiles: o
                .and_then(|o| o.get("profiles"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            maker_fork: env("KOJO_CMUX_MAKER_FORK").or_else(|| s("makerFork")),
            workspace: env("KOJO_CMUX_WORKSPACE").or_else(|| s("workspace")),
            rehearsal: env("KOJO_CMUX_REHEARSAL").is_some_and(|v| v == "1"),
            cards_dir: env("KOJO_CMUX_CARDS_DIR")
                .or_else(|| s("cardsDir"))
                .map(PathBuf::from),
            worktrees_dir: s("worktreesDir").map(PathBuf::from),
        }
    }
}

/// Everything a plan needs, read once by the caller.
pub struct Ctx {
    pub repo_root: PathBuf,
    /// owner/name of the app repo.
    pub app_repo: String,
    pub base: String,
    pub prefix: String,
    pub home: PathBuf,
    pub opts: Opts,
}

/// One dispatch, fully decided before anything runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub session: String,
    /// Harness profile passed to `-m`.
    pub profile: String,
    pub policy: String,
    pub cwd: PathBuf,
    /// (worktree folder, branch) for writer stations.
    pub worktree: Option<(PathBuf, String)>,
    pub prompt: String,
}

fn ok_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !s.starts_with('-')
}

fn ok_sha(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// A profile name, checked so a token pasted into kojo.json or env is refused, never used.
fn ok_profile(s: &str) -> bool {
    let token_like = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "sk-"]
        .iter()
        .any(|p| s.contains(p));
    !token_like
        && !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_./".contains(c))
}

/// The harness profile for a station: env `KOJO_CMUX_PROFILE_<STATION>`, then
/// `options.profiles.<station>`, then `<harness>-kojo-<bot>` (claude-kojo-maker,
/// codex-kojo-critic, ...) when that profile exists, else
/// the plain harness (the owner's own sign-in).
pub fn profile(
    station: &str,
    run: &StationRun,
    opts: &Opts,
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&str) -> bool,
) -> Result<String, String> {
    let given = env(&format!(
        "KOJO_CMUX_PROFILE_{}",
        station.to_ascii_uppercase()
    ))
    .or_else(|| {
        opts.profiles
            .get(station)
            .and_then(Value::as_str)
            .map(String::from)
    });
    if let Some(p) = given {
        return if ok_profile(&p) {
            Ok(p)
        } else {
            Err(format!("harness profile for {station} is not a profile name; put tokens in the profile with cmux harness secret set, never in kojo.json or env"))
        };
    }
    let conventional = format!("{}-kojo-{}", run.harness, run.identity);
    Ok(if exists(&conventional) {
        conventional
    } else {
        run.harness.to_string()
    })
}

/// "Fix login page!" -> "fix-login-page" (at most 40 chars).
pub fn slug(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.chars().take(40).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() {
        "card".into()
    } else {
        s
    }
}

/// The card file: `<cardsDir>/<ID>.md` (default `<repo>/.kojo/cards`). Holds the card and its
/// frozen spec; the first `# ` line is the title.
pub fn card_path(ctx: &Ctx, id: &str) -> PathBuf {
    let dir = ctx
        .opts
        .cards_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(".kojo/cards"));
    let dir = if dir.is_absolute() {
        dir
    } else {
        ctx.repo_root.join(dir)
    };
    dir.join(format!("{id}.md"))
}

/// Decide the whole dispatch. Pure: no process runs, nothing is written.
pub fn plan(
    job: &StationJob,
    ctx: &Ctx,
    instructions: &str,
    card: Option<&str>,
    profile: String,
) -> Result<Plan, String> {
    let id = job.work_item_id.as_str();
    if !ok_id(id) {
        return Err(format!(
            "work item id {id:?} must be letters, digits and dashes (KEY-123)"
        ));
    }
    let run = station_run(&job.station)
        .ok_or_else(|| format!("station {} is not dispatched on cmux", job.station))?;
    let sha = match job.sha.as_deref() {
        Some(s) if !ok_sha(s) => return Err(format!("sha {s:?} is not a commit id")),
        s => s,
    };
    let sha7 = sha
        .map(|s| s[..7].to_string())
        .unwrap_or_else(|| "nosha".into());
    // acpmux lowercases launcher names; do it here so the run id is the session name.
    let session = format!("{id}-{}-{sha7}", job.station).to_ascii_lowercase();
    let title = card
        .and_then(|c| c.lines().find_map(|l| l.strip_prefix("# ")))
        .unwrap_or(id);
    let worktree = run.writer.then(|| {
        let repo = ctx
            .repo_root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".into());
        let dir = ctx
            .opts
            .worktrees_dir
            .clone()
            .unwrap_or_else(|| ctx.home.join(".cmux/worktrees"))
            .join(repo)
            .join(id.to_ascii_lowercase());
        (dir, format!("{}{id}-{}", ctx.prefix, slug(title)))
    });
    let cwd = worktree
        .as_ref()
        .map(|w| w.0.clone())
        .unwrap_or_else(|| ctx.repo_root.clone());

    let mut p = format!(
        "{instructions}\n\n---\nKojo dispatched this through cmux. Station: {st}. Card: {id}.\nApp repo: {app}. Base branch: {base}. Never merge anything: the owner merges.\nYour GitHub identity is this session's environment (GH_TOKEN, git author); never print, copy or ask for a token.\n",
        st = job.station,
        app = ctx.app_repo,
        base = ctx.base,
    );
    match (&worktree, run.policy) {
        (Some((dir, branch)), _) => {
            p += &format!(
                "Work only in {} on branch {branch} (made from origin/{}).\n",
                dir.display(),
                ctx.base
            );
            p += &match &ctx.opts.maker_fork {
                _ if ctx.opts.rehearsal => {
                    "Rehearsal: commit locally only. Never push and never open a PR.\n".into()
                }
                Some(fork) => format!(
                    "Push to the remote kojo-fork ({fork}) only, then open the PR with: gh pr create --repo {} --base {} --head {}:{branch}\n",
                    ctx.app_repo,
                    ctx.base,
                    fork.split('/').next().unwrap_or(fork)
                ),
                None => format!("Push the branch to origin, then open the PR into {}.\n", ctx.base),
            };
        }
        (None, "review") => {
            p += "This session is read-only: the daemon denies every write. Run one plain read-only command per tool call (git show, git diff, git log, rg, ls, cat, sed -n): a command with a newline, &&, ;, | or a redirect is denied and ends your turn. Your verdict is your final reply; Kojo posts it.\n"
        }
        _ => p += "Read and prove only; do not change files.\n",
    }
    p += &format!("Head SHA: {}\n", sha.unwrap_or("none"));
    p += &match card {
        Some(c) => format!("\nCard and frozen spec:\n\n{c}\n"),
        None => format!(
            "\nNo card file at {}: read card {id} and its frozen spec from the tracker.\n",
            card_path(ctx, id).display()
        ),
    };
    Ok(Plan {
        session,
        profile,
        policy: run.policy.into(),
        cwd,
        worktree,
        prompt: p,
    })
}

/// `cmux acp new` arguments for a plan: create only, the prompt goes in with `send --no-wait`.
pub fn new_args(plan: &Plan, job: &StationJob) -> Vec<String> {
    let mut a: Vec<String> = [
        "acp",
        "new",
        "-n",
        &plan.session,
        "-m",
        &plan.profile,
        "--policy",
        &plan.policy,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.extend([
        "--cwd".into(),
        plan.cwd.display().to_string(),
        "-d".into(),
        "--no-parent".into(),
        "--tag".into(),
        format!("kojo-card={}", job.work_item_id),
        "--tag".into(),
        format!("kojo-station={}", job.station),
    ]);
    a
}

fn bin() -> String {
    std::env::var("KOJO_CMUX_BIN").unwrap_or_else(|_| "cmux".into())
}

fn run(cmd: &mut Command, stdin: Option<&str>) -> Result<String, String> {
    let shown = format!("{cmd:?}");
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{shown}: {e}"))?;
    if let (Some(text), Some(mut si)) = (stdin, child.stdin.take()) {
        use std::io::Write;
        si.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "{shown} exited {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Harness profiles cmux knows on this machine.
pub fn known_profiles() -> Vec<String> {
    run(
        Command::new(bin()).args(["--json", "harness", "list"]),
        None,
    )
    .ok()
    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    .and_then(|v| v.get("harnesses").and_then(Value::as_array).cloned())
    .unwrap_or_default()
    .iter()
    .filter_map(|h| h.get("id").and_then(Value::as_str).map(String::from))
    .collect()
}

/// The worktree for a writer: reused when there, else made on its kojo/ branch from origin/base.
fn ensure_worktree(ctx: &Ctx, dir: &Path, branch: &str, fork: Option<&str>) -> Result<(), String> {
    let git = |args: &[&str]| {
        run(
            Command::new("git").arg("-C").arg(&ctx.repo_root).args(args),
            None,
        )
    };
    if !dir.exists() {
        git(&["fetch", "origin", &ctx.base])?;
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let d = dir.display().to_string();
        // KOJO_CMUX_START_REF: start from another ref (a rehearsal before the repo's kojo
        // onboarding reaches its base). PRs still target the base.
        let start = std::env::var("KOJO_CMUX_START_REF")
            .ok()
            .filter(|r| !r.is_empty() && !r.starts_with('-'))
            .unwrap_or_else(|| format!("origin/{}", ctx.base));
        git(&["worktree", "add", "-b", branch, &d, &start])?;
    }
    if let Some(fork) = fork {
        let url = format!("https://github.com/{fork}.git");
        if git(&["remote", "get-url", "kojo-fork"]).is_err() {
            git(&["remote", "add", "kojo-fork", &url])?;
        }
    }
    Ok(())
}

/// Hooks are per machine and gitignored, so a new worktree has none: wire kojo's guard before a
/// writer starts there. A base without kojo.json cannot be guarded (and the guard refuses every
/// step there as tampering), so no writer starts on one.
fn wire_guard(dir: &Path) -> Result<(), String> {
    if !dir.join(crate::CONFIG_NAME).exists() {
        return Err(format!("{} has no kojo.json, so kojo's guard cannot be wired for the writer; merge the repo's kojo onboarding into its base first (or set KOJO_CMUX_START_REF to a ref that has it)", dir.display()));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    run(
        Command::new(exe)
            .args([
                "init",
                "--non-interactive",
                "--routines",
                "none",
                "--repo-root",
            ])
            .arg(dir),
        None,
    )
    .map(|_| ())
}

/// The first pane of a workspace, to show the chat in.
fn pane_of(workspace: &str) -> Option<String> {
    let s = run(
        Command::new(bin()).args(["--json", "pane", "list", "--workspace", workspace]),
        None,
    )
    .ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    v.as_array()?.first()?.get("id")?.as_str().map(String::from)
}

/// Run a plan: worktree, session, prompt, chat tab. Returns the run id (the session name).
pub fn execute(plan: &Plan, job: &StationJob, ctx: &Ctx) -> Result<String, String> {
    if let Some((dir, branch)) = &plan.worktree {
        ensure_worktree(ctx, dir, branch, ctx.opts.maker_fork.as_deref())?;
        wire_guard(dir)?;
    }
    // Every run is a fresh session. acpmux keeps old names (archived too), so a re-dispatch of
    // the same card, station and SHA takes NAME-2, NAME-3, ...
    let mut plan = plan.clone();
    let base = plan.session.clone();
    let mut n = 1;
    loop {
        match run(Command::new(bin()).args(new_args(&plan, job)), None) {
            Err(e) if e.contains("is taken") && n < 20 => {
                n += 1;
                plan.session = format!("{base}-{n}");
            }
            r => break r.map(|_| ())?,
        };
    }
    run(
        Command::new(bin()).args(["acp", "send", "--no-wait", &plan.session, "-"]),
        Some(&plan.prompt),
    )?;
    if let Some(pane) = ctx.opts.workspace.as_deref().and_then(pane_of) {
        // Best effort: the session runs whether or not a tab shows it.
        let _ = run(
            Command::new(bin()).args(["acp", "open-tab", &plan.session, "--target", &pane]),
            None,
        );
    }
    Ok(plan.session.clone())
}

/// The plan as JSON (for --dry-run). Shows names and commands; never an env value.
pub fn plan_json(plan: &Plan, job: &StationJob) -> Value {
    json!({
        "session": plan.session,
        "profile": plan.profile,
        "policy": plan.policy,
        "cwd": plan.cwd,
        "worktree": plan.worktree.as_ref().map(|(d, b)| json!({"dir": d, "branch": b})),
        "command": std::iter::once(bin()).chain(new_args(plan, job)).collect::<Vec<_>>(),
        "prompt": plan.prompt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(opts: Opts) -> Ctx {
        Ctx {
            repo_root: "/r/tethr".into(),
            app_repo: "o/tethr".into(),
            base: "staging".into(),
            prefix: "kojo/".into(),
            home: "/h".into(),
            opts,
        }
    }
    fn job(st: &str, sha: Option<&str>) -> StationJob {
        StationJob {
            station: st.into(),
            work_item_id: "TETHR-7".into(),
            sha: sha.map(String::from),
            fresh_context: st != "maker",
        }
    }
    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn maker_gets_a_kojo_branch_worktree_off_staging_and_approve_edits() {
        let card = "# Fix the login page!\n\nSpec: one line.";
        let p = plan(
            &job("maker", None),
            &ctx(Opts::default()),
            "MAKER",
            Some(card),
            "claude".into(),
        )
        .unwrap();
        assert_eq!(p.session, "tethr-7-maker-nosha");
        assert_eq!(p.policy, "approve-edits");
        let (dir, branch) = p.worktree.clone().unwrap();
        assert_eq!(branch, "kojo/TETHR-7-fix-the-login-page");
        assert_eq!(dir, PathBuf::from("/h/.cmux/worktrees/tethr/tethr-7"));
        assert_eq!(p.cwd, dir);
        assert!(p.prompt.starts_with("MAKER"));
        assert!(p.prompt.contains("Spec: one line.") && p.prompt.contains("Never merge"));
        assert!(p.prompt.contains("Push the branch to origin"));
    }

    #[test]
    fn critic_is_codex_review_on_the_repo_with_the_sha() {
        let p = plan(
            &job("critic", Some(SHA)),
            &ctx(Opts::default()),
            "CRITIC",
            None,
            "codex".into(),
        )
        .unwrap();
        assert_eq!(p.session, "tethr-7-critic-0123456");
        assert_eq!((p.policy.as_str(), p.worktree.is_none()), ("review", true));
        assert_eq!(p.cwd, PathBuf::from("/r/tethr"));
        assert!(p.prompt.contains(&format!("Head SHA: {SHA}")));
        assert!(p.prompt.contains("read-only") && p.prompt.contains(".kojo/cards/TETHR-7.md"));
        let a = new_args(&p, &job("critic", Some(SHA)));
        let i = a.iter().position(|x| x == "--policy").unwrap();
        assert_eq!(a[i + 1], "review");
        assert!(a.contains(&"-d".to_string()) && a.contains(&"kojo-card=TETHR-7".to_string()));
    }

    #[test]
    fn station_table_keeps_writers_on_claude_and_other_vendors_read_only() {
        for st in ["critic", "sentinel", "recorder", "inquiry", "watch"] {
            assert_eq!(station_run(st).unwrap().policy, "review", "{st}");
        }
        assert_eq!(station_run("witness").unwrap().policy, "approve-reads");
        for st in stations_dispatched() {
            let r = station_run(st).unwrap();
            assert!(r.harness == "claude" || r.policy == "review", "{st}");
            assert_ne!(r.policy, "approve-all", "{st}");
        }
        assert!(station_run("desk").is_none());
    }
    fn stations_dispatched() -> Vec<&'static str> {
        crate::stations::names()
            .into_iter()
            .filter(|s| *s != "desk")
            .collect()
    }

    #[test]
    fn bad_ids_and_shas_are_refused() {
        let c = ctx(Opts::default());
        let mut j = job("critic", Some("nothex!"));
        assert!(plan(&j, &c, "", None, "codex".into()).is_err());
        j.sha = None;
        j.work_item_id = "../../etc".into();
        assert!(plan(&j, &c, "", None, "codex".into()).is_err());
        j.work_item_id = "T-1".into();
        j.station = "desk".into();
        assert!(plan(&j, &c, "", None, "codex".into()).is_err());
    }

    #[test]
    fn identity_profile_env_then_options_then_convention_then_plain() {
        let maker = station_run("maker").unwrap();
        let yes = |n: &str| n == "claude-kojo-maker";
        let no = |_: &str| false;
        assert_eq!(
            profile("maker", &maker, &Opts::default(), &none, &no).unwrap(),
            "claude"
        );
        assert_eq!(
            profile("maker", &maker, &Opts::default(), &none, &yes).unwrap(),
            "claude-kojo-maker"
        );
        let opts = Opts::from(Some(&json!({"profiles": {"maker": "claude-bot"}})), &none);
        assert_eq!(
            profile("maker", &maker, &opts, &none, &yes).unwrap(),
            "claude-bot"
        );
        let env = |k: &str| (k == "KOJO_CMUX_PROFILE_MAKER").then(|| "claude-x".to_string());
        assert_eq!(
            profile("maker", &maker, &opts, &env, &yes).unwrap(),
            "claude-x"
        );
        let sentinel = station_run("sentinel").unwrap();
        let has = |n: &str| n == "codex-kojo-critic";
        assert_eq!(
            profile("sentinel", &sentinel, &Opts::default(), &none, &has).unwrap(),
            "codex-kojo-critic"
        );
        for (st, bot) in [
            ("critic", "critic"),
            ("witness", "witness"),
            ("recorder", "recorder"),
            ("spec", "spec"),
            ("scribe", "maker"),
        ] {
            assert_eq!(station_run(st).unwrap().identity, bot, "{st}");
        }
        let leak = Opts::from(Some(&json!({"profiles": {"maker": "ghp_abc123"}})), &none);
        assert!(profile("maker", &maker, &leak, &none, &no).is_err());
    }

    #[test]
    fn maker_fork_opens_the_pr_from_the_fork() {
        let opts = Opts::from(Some(&json!({"makerFork": "kojo-bot/tethr"})), &none);
        let p = plan(
            &job("maker", None),
            &ctx(opts),
            "",
            Some("# x"),
            "claude".into(),
        )
        .unwrap();
        assert!(
            p.prompt.contains("--head kojo-bot:kojo/TETHR-7-x"),
            "{}",
            p.prompt
        );
        assert!(p.prompt.contains("kojo-fork"));
        let env = |k: &str| (k == "KOJO_CMUX_REHEARSAL").then(|| "1".to_string());
        let opts = Opts::from(Some(&json!({"makerFork": "kojo-bot/tethr"})), &env);
        let p = plan(
            &job("maker", None),
            &ctx(opts),
            "",
            Some("# x"),
            "claude".into(),
        )
        .unwrap();
        assert!(p.prompt.contains("Never push") && !p.prompt.contains("gh pr create"));
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Fix  the: Login!"), "fix-the-login");
        assert_eq!(slug("!!!"), "card");
        assert!(slug(&"a".repeat(80)).len() <= 40);
    }
}
