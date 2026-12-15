//! `kojo try`: a local, non-destructive rehearsal of one Kojo card.
//!
//! Proves a repo is Kojo-ready without touching it: validates `kojo.json`, runs doctor,
//! builds a throwaway clone that shares objects with the repo, cuts a synthetic branch named
//! by the repo's own rules, commits a one-line smoke note, runs the core gates on that commit,
//! then deletes the clone. Zero pushes, zero merges, zero refs or files written in the repo.
//!
//! Exit codes: 0 every step passed (warnings allowed), 1 a gate failed, 2 preflight stopped
//! (kojo.json or doctor), 3 unknown (the sandbox could not be built). Unknown is never a pass.

use crate::config::{self, KojoConfig};
use crate::gates::{self, Ctx};
use crate::glob::GlobSet;
use crate::guard;
use crate::report::Report;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const EXIT_TRY_FAIL: i32 = 1;
pub const EXIT_TRY_STOP: i32 = 2;
pub const EXIT_TRY_UNKNOWN: i32 = 3;

/// The gate steps `kojo try` runs on the synthetic commit, in order.
pub const GATE_STEPS: [&str; 9] = [
    "branch-name",
    "fresh",
    "slice-size",
    "tier0",
    "pr-body",
    "scope",
    "tokens",
    "ratchet",
    "guard",
];

/// Slug of the synthetic branch.
pub const TRY_SLUG: &str = "kojo-try";

/// A command the guard must always deny. Proves the guard is wired, not just present.
pub const GUARD_PROBE: &str = r#"{"tool_input":{"command":"git push origin HEAD:main"}}"#;

/// Outcome of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Pass,
    Warn,
    Fail,
    Skip,
}

impl StepStatus {
    pub fn tag(self) -> &'static str {
        match self {
            StepStatus::Pass => "PASS",
            StepStatus::Warn => "WARN",
            StepStatus::Fail => "FAIL",
            StepStatus::Skip => "SKIP",
        }
    }
}

/// One row of the try table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: String,
    pub status: StepStatus,
    pub exit_code: i32,
    pub ms: u64,
    pub detail: String,
    pub fixes: Vec<String>,
}

impl Step {
    pub fn new(id: &str, status: StepStatus, exit_code: i32, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status,
            exit_code,
            ms: 0,
            detail: detail.into(),
            fixes: vec![],
        }
    }
    pub fn with_fix(mut self, f: impl Into<String>) -> Self {
        self.fixes.push(f.into());
        self
    }
    pub fn timed(mut self, t: Instant) -> Self {
        self.ms = t.elapsed().as_millis() as u64;
        self
    }
    /// Pass on exit 0, fail otherwise. Detail is the last non-FIX line.
    pub fn from_report(id: &str, r: &Report) -> Self {
        let detail = r
            .lines
            .iter()
            .rev()
            .find(|l| !l.starts_with("FIX: ") && !l.trim().is_empty())
            .map(|l| l.trim().to_string())
            .unwrap_or_default();
        Self {
            id: id.into(),
            status: if r.code == 0 {
                StepStatus::Pass
            } else {
                StepStatus::Fail
            },
            exit_code: r.code,
            ms: 0,
            detail,
            fixes: r.fixes().into_iter().map(String::from).collect(),
        }
    }
    fn skip(id: &str, why: &str) -> Self {
        Self::new(id, StepStatus::Skip, 0, why)
    }
}

/// What a try run will do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub repo_root: String,
    pub base_branch: String,
    /// Ref in the repo the sandbox starts from (remote-tracking first, then local).
    pub base_ref: String,
    pub issue_key: String,
    pub branch: String,
    pub note_path: String,
    /// temp-clone: shares objects with the repo, owns its refs, deleted at the end.
    pub sandbox: String,
    pub steps: Vec<String>,
}

/// Options for one run.
#[derive(Debug, Clone)]
pub struct TryOpts {
    pub root: PathBuf,
    pub keep: bool,
    pub dry_run: bool,
    /// The kojo binary, for the guard pin check.
    pub exe: Option<PathBuf>,
}

/// Result of one run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryOutcome {
    pub ok: bool,
    pub code: i32,
    pub dry_run: bool,
    pub plan: Option<Plan>,
    pub steps: Vec<Step>,
    pub total_ms: u64,
    pub sandbox_dir: Option<String>,
    pub kept: bool,
    pub cleaned_up: bool,
    pub pushed: bool,
    pub merged: bool,
}

impl TryOutcome {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self)
            .unwrap_or_else(|_| json!({"ok": false, "code": EXIT_TRY_UNKNOWN}))
    }
    pub fn count(&self, s: StepStatus) -> usize {
        self.steps.iter().filter(|x| x.status == s).count()
    }
    /// Scannable table: one row per step, FIX lines under failing rows, verdict last.
    pub fn text(&self) -> String {
        let mut o = String::new();
        if let Some(p) = &self.plan {
            o.push_str(&format!(
                "kojo try  base {} ({})  branch {}  note {}\n",
                p.base_branch, p.base_ref, p.branch, p.note_path
            ));
        }
        if self.dry_run {
            o.push_str("DRY RUN  nothing created. Plan:\n");
            if let Some(p) = &self.plan {
                o.push_str(&format!(
                    "  1. temp clone of {} sharing objects, base {}\n",
                    p.repo_root, p.base_ref
                ));
                o.push_str(&format!(
                    "  2. branch {} with a 1-line note in {}\n",
                    p.branch, p.note_path
                ));
                o.push_str(&format!("  3. gates: {}\n", p.steps.join(", ")));
                o.push_str("  4. delete the temp clone (no push, no merge)\n");
            }
        }
        o.push_str(&format!(
            "{:<12} {:<6} {:>4} {:>6}  {}\n",
            "STEP", "STATUS", "EXIT", "MS", "DETAIL"
        ));
        for s in &self.steps {
            let detail: String = s.detail.chars().take(90).collect();
            o.push_str(&format!(
                "{:<12} {:<6} {:>4} {:>6}  {}\n",
                s.id,
                s.status.tag(),
                s.exit_code,
                s.ms,
                detail
            ));
            if s.status != StepStatus::Pass {
                for f in &s.fixes {
                    o.push_str(&format!("FIX: {f}\n"));
                }
            }
        }
        let verdict = match self.code {
            0 => "TRY PASS",
            EXIT_TRY_STOP => "TRY STOP",
            EXIT_TRY_UNKNOWN => "TRY UNKNOWN",
            _ => "TRY FAIL",
        };
        let tail = if self.dry_run {
            "dry run, nothing created".to_string()
        } else if self.kept {
            format!(
                "temp clone kept at {} (--keep)",
                self.sandbox_dir.as_deref().unwrap_or("?")
            )
        } else if self.cleaned_up {
            "temp clone removed".to_string()
        } else {
            "nothing to clean up".to_string()
        };
        o.push_str(&format!(
            "{verdict}  {} passed, {} warning(s), {} failed, {} skipped ({} ms). {tail}. No push, no merge.\n",
            self.count(StepStatus::Pass),
            self.count(StepStatus::Warn),
            self.count(StepStatus::Fail),
            self.count(StepStatus::Skip),
            self.total_ms
        ));
        o
    }
}

/// A sample issue key that matches repo.issueKeyPattern and the branch-name gate.
pub fn sample_issue_key(cfg: &KojoConfig) -> Result<String, String> {
    let gate_key = Regex::new(r"^[A-Z][A-Z0-9]{1,9}-[0-9]+$").expect("static regex");
    let mut cands: Vec<String> = Vec::new();
    match cfg.team_key() {
        Some(t) => {
            cands.push(format!("{t}-0"));
            cands.push(format!("{t}-1"));
        }
        None => {
            for c in ["TRY-1", "TRY-0", "KOJO-1", "AB-1"] {
                cands.push(c.into());
            }
        }
    }
    let pat = cfg.str("repo.issueKeyPattern");
    let re = match pat {
        Some(p) => {
            Some(Regex::new(p).map_err(|e| format!("repo.issueKeyPattern is not a regex: {e}"))?)
        }
        None => None,
    };
    cands
        .into_iter()
        .find(|c| gate_key.is_match(c) && re.as_ref().map(|r| r.is_match(c)).unwrap_or(true))
        .ok_or_else(|| {
            format!(
                "no sample key like TRY-1 matches repo.issueKeyPattern {}",
                pat.unwrap_or("")
            )
        })
}

/// A note path that is not protected and, where possible, tier-0 eligible and not blocked.
pub fn pick_note_path(cfg: &KojoConfig) -> String {
    let protected = cfg.strings("boundaries.protectedPaths");
    let blocked = cfg.strings("boundaries.tier0BlockedPaths");
    let eligible = cfg.strings("boundaries.tier0EligiblePaths");
    let prot = GlobSet::new(protected.iter().map(String::as_str));
    let block = GlobSet::new(blocked.iter().map(String::as_str));
    let elig = GlobSet::new(eligible.iter().map(String::as_str));
    let mut cands: Vec<String> = vec!["kojo-try.md".into(), "docs/kojo-try.md".into()];
    if let Some(a) = cfg.str("docs.agentsGuide") {
        cands.push(a.to_string());
    }
    let ideal = cands.iter().find(|c| {
        !prot.is_match(c) && !block.is_match(c) && (eligible.is_empty() || elig.is_match(c))
    });
    ideal
        .or_else(|| cands.iter().find(|c| !prot.is_match(c)))
        .unwrap_or(&cands[0])
        .clone()
}

/// The one line the synthetic commit adds.
pub fn smoke_line(issue_key: &str) -> String {
    format!(
        "Kojo try smoke note for {issue_key}. Safe to delete; it only ever lived in a temp clone."
    )
}

/// A complete PR body for the synthetic change (every part the pr-body gate requires).
pub fn pr_body_text(issue_key: &str, branch: &str, note_path: &str) -> String {
    let fence = "```";
    [
        "## What".to_string(),
        format!("Adds one smoke line to {note_path} on {branch} ({issue_key})."),
        String::new(),
        "## Why".into(),
        "kojo try rehearses one card end to end without touching the repo.".into(),
        String::new(),
        "## Proof".into(),
        "| Criterion | Before | After | Proof |".into(),
        "|---|---|---|---|".into(),
        "| C1 note exists | absent | 1 line | git show |".into(),
        String::new(),
        fence.into(),
        "$ git show --stat HEAD".into(),
        format!(" {note_path} | 1 +"),
        fence.into(),
        String::new(),
        "## Risk".into(),
        "None: docs only, temp clone, no push, no merge.".into(),
        String::new(),
        "## Next".into(),
        "Nothing. The temp clone is deleted after the run.".into(),
        String::new(),
        "Written by Kojo (Maker)".into(),
    ]
    .join("\n")
        + "\n"
}

/// The ref in the repo the sandbox starts from.
pub fn base_ref(root: &Path, base: &str) -> Option<String> {
    [
        format!("refs/remotes/origin/{base}"),
        format!("refs/heads/{base}"),
    ]
    .into_iter()
    .find(|r| crate::git::git_ok(root, &["rev-parse", "--verify", "--quiet", r]))
}

/// Build the plan from a valid config. Err is (detail, fix).
pub fn make_plan(root: &Path, cfg: &KojoConfig) -> Result<Plan, (String, String)> {
    let base = cfg.base_branch();
    let issue_key = sample_issue_key(cfg).map_err(|e| {
        (
            e,
            "set repo.issueKeyPattern in kojo.json to a key regex like ^ABC-[0-9]+$".to_string(),
        )
    })?;
    let bref = base_ref(root, &base).ok_or_else(|| {
        (
            format!("base branch {base} not found locally or on origin"),
            format!("git branch {base}   (or set repo.defaultBaseBranch in kojo.json)"),
        )
    })?;
    Ok(Plan {
        repo_root: root.display().to_string(),
        base_branch: base,
        base_ref: bref,
        branch: format!("{}{issue_key}-{TRY_SLUG}", cfg.branch_prefix()),
        issue_key,
        note_path: pick_note_path(cfg),
        sandbox: "temp-clone".into(),
        steps: GATE_STEPS.iter().map(|s| s.to_string()).collect(),
    })
}

/// Validate kojo.json at the repo root. Fail closed with exact FIX lines.
pub fn config_step(root: &Path) -> (Step, Option<KojoConfig>) {
    let t = Instant::now();
    let cfg = match config::load(root) {
        Ok(c) => c,
        Err(r) => {
            let mut s = Step::from_report("config", &r);
            s.exit_code = EXIT_TRY_STOP;
            return (s.timed(t), None);
        }
    };
    let errs: Vec<_> = config::validate_value(&cfg.raw)
        .into_iter()
        .filter(|d| d.is_error())
        .collect();
    if !errs.is_empty() {
        let mut s = Step::new(
            "config",
            StepStatus::Fail,
            EXIT_TRY_STOP,
            format!(
                "kojo.json invalid: {} problem(s), first {}: {}",
                errs.len(),
                errs[0].path,
                errs[0].msg
            ),
        );
        for e in &errs {
            s.fixes.push(e.fix.clone());
        }
        return (s.timed(t), None);
    }
    let ver = cfg.str("schemaVersion").unwrap_or("?").to_string();
    (
        Step::new(
            "config",
            StepStatus::Pass,
            0,
            format!("kojo.json valid (schemaVersion {ver})"),
        )
        .timed(t),
        Some(cfg),
    )
}

/// Guard: pinned binary (when known) and a probe the guard must deny.
pub fn guard_step(exe: Option<&Path>, root: &Path) -> Step {
    let t = Instant::now();
    let tamper = exe
        .map(|e| guard::tamper_state(e, Some(root)))
        .unwrap_or(guard::Tamper::Missing);
    let probe = guard::decide(GUARD_PROBE, None, tamper);
    if probe.permission != guard::Permission::Deny {
        return Step::new("guard", StepStatus::Fail, 2, "guard allowed a push to main")
            .with_fix("reinstall kojo from a trusted build; the guard must deny pushes to protected branches")
            .timed(t);
    }
    let pin = "kojo init (wires the hooks, pinned to this binary)";
    match tamper {
        guard::Tamper::Ok => Step::new(
            "guard",
            StepStatus::Pass,
            0,
            "binary matches the pin in the hooks; probe denied",
        ),
        guard::Tamper::Missing => Step::new(
            "guard",
            StepStatus::Warn,
            3,
            "hooks not wired, so no pin to check; probe denied",
        )
        .with_fix(pin),
        guard::Tamper::Mismatch => Step::new(
            "guard",
            StepStatus::Fail,
            3,
            "binary does not match the sha256 pinned in the hooks",
        )
        .with_fix("kojo init (re-pins the hooks and MCP entry to this binary)"),
    }
    .timed(t)
}

/// Git in the sandbox: no hooks, no signing, no prompts, a fixed throwaway identity.
fn sgit(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = crate::git::command(Some(dir))
        .args([
            "-c",
            "user.name=kojo-try",
            "-c",
            "user.email=kojo-try@localhost.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|e| format!("git not runnable: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Removes the sandbox on drop unless kept.
struct Sandbox {
    dir: PathBuf,
    keep: bool,
}

impl Sandbox {
    fn new(keep: bool) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("kojo-try-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        Ok(Self { dir, keep })
    }
    fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Clone, overlay the working kojo.json into the base when it differs, branch, commit the note.
/// `rel` inside the sandbox `repo`, or an error. Refuses absolute paths, `..`, and any
/// existing component that is a symlink (a base branch can commit one pointing anywhere), and
/// checks the canonical parent is inside the canonical sandbox repo.
fn sandbox_path(repo: &Path, rel: &str) -> Result<PathBuf, String> {
    let rp = Path::new(rel);
    if rel.is_empty()
        || rp.is_absolute()
        || rp
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(format!("unsafe sandbox path {rel}"));
    }
    let mut cur = repo.to_path_buf();
    for c in rp.components() {
        cur.push(c);
        if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!(
                "refusing to follow the symlink {} in the sandbox (it could write outside it)",
                cur.strip_prefix(repo).unwrap_or(&cur).display()
            ));
        }
    }
    let canon_repo = std::fs::canonicalize(repo).map_err(|e| e.to_string())?;
    let mut parent = cur.parent().map(Path::to_path_buf).unwrap_or_default();
    while !parent.exists() {
        match parent.parent() {
            Some(p) => parent = p.to_path_buf(),
            None => break,
        }
    }
    let canon_parent = std::fs::canonicalize(&parent).map_err(|e| e.to_string())?;
    if !canon_parent.starts_with(&canon_repo) {
        return Err(format!("sandbox path {rel} resolves outside the sandbox"));
    }
    Ok(cur)
}

fn build(sb: &Sandbox, root: &Path, plan: &Plan) -> Result<String, String> {
    let repo = sb.repo();
    let repo_s = repo.to_string_lossy().to_string();
    let root_s = root.to_string_lossy().to_string();
    sgit(
        &sb.dir,
        &[
            "clone",
            "--quiet",
            "--shared",
            "--no-checkout",
            "--",
            &root_s,
            &repo_s,
        ],
    )?;
    let tracking = format!("refs/remotes/origin/{}", plan.base_branch);
    if plan.base_ref != format!("refs/heads/{}", plan.base_branch) {
        sgit(
            &repo,
            &[
                "fetch",
                crate::git::UPLOAD_PACK,
                "--quiet",
                "origin",
                &format!("+{}:{tracking}", plan.base_ref),
            ],
        )?;
    }
    sgit(&repo, &["checkout", "--quiet", "--detach", &tracking])?;
    let mut overlay = false;
    let want = std::fs::read(root.join(crate::CONFIG_NAME))
        .map_err(|e| format!("cannot read kojo.json: {e}"))?;
    let cfg_path = sandbox_path(&repo, crate::CONFIG_NAME)?;
    let have = std::fs::read(&cfg_path).ok();
    if have.as_deref() != Some(want.as_slice()) {
        std::fs::write(&cfg_path, &want).map_err(|e| e.to_string())?;
        sgit(&repo, &["add", "--", crate::CONFIG_NAME])?;
        sgit(
            &repo,
            &["commit", "--quiet", "-m", "kojo try: working kojo.json"],
        )?;
        sgit(&repo, &["update-ref", &tracking, "HEAD"])?;
        overlay = true;
    }
    sgit(&repo, &["checkout", "--quiet", "-b", &plan.branch])?;
    let note = sandbox_path(&repo, &plan.note_path)?;
    if let Some(dir) = note.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let note = sandbox_path(&repo, &plan.note_path)?;
    let mut body = std::fs::read_to_string(&note).unwrap_or_default();
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(&smoke_line(&plan.issue_key));
    body.push('\n');
    std::fs::write(&note, body).map_err(|e| e.to_string())?;
    sgit(&repo, &["add", "--", &plan.note_path])?;
    sgit(
        &repo,
        &[
            "commit",
            "--quiet",
            "-m",
            &format!("{} kojo try smoke note", plan.issue_key),
        ],
    )?;
    let head = sgit(&repo, &["rev-parse", "HEAD"])?.trim().to_string();
    Ok(format!(
        "temp clone at {} on {}{}",
        &head[..12.min(head.len())],
        plan.branch,
        if overlay {
            " (working kojo.json overlaid on base)"
        } else {
            ""
        }
    ))
}

/// Run every gate on the synthetic commit.
fn gate_steps(
    repo: &Path,
    root: &Path,
    plan: &Plan,
    body_file: &Path,
    exe: Option<&Path>,
) -> Vec<Step> {
    let ctx = Ctx::new(repo);
    let allowed = vec![plan.note_path.clone()];
    let mut out = Vec::new();
    for id in GATE_STEPS {
        let t = Instant::now();
        let step = match id {
            "branch-name" => Step::from_report(id, &gates::branch_name(&ctx, &plan.branch, None)),
            "fresh" => Step::from_report(id, &gates::fresh(&ctx, None, "origin", true)),
            "slice-size" => Step::from_report(id, &gates::slice_size(&ctx, None, None)),
            "tier0" => Step::from_report(id, &gates::tier0(&ctx, None)),
            "pr-body" => Step::from_report(id, &gates::pr_body(body_file, false, 40)),
            "scope" => Step::from_report(id, &gates::scope(&ctx, None, &allowed, None)),
            "tokens" => Step::from_report(id, &gates::tokens(&ctx, None)),
            "ratchet" => Step::from_report(id, &gates::ratchet(&ctx, None)),
            "guard" => guard_step(exe, root),
            _ => Step::new(id, StepStatus::Fail, EXIT_TRY_UNKNOWN, "unknown step"),
        };
        out.push(step.timed(t));
    }
    out
}

/// Run `kojo try`. `doctor` is called only after kojo.json validates.
pub fn run(opts: &TryOpts, doctor: &dyn Fn(&Path) -> Step) -> TryOutcome {
    let start = Instant::now();
    let mut o = TryOutcome {
        ok: false,
        code: EXIT_TRY_UNKNOWN,
        dry_run: opts.dry_run,
        plan: None,
        steps: vec![],
        total_ms: 0,
        sandbox_dir: None,
        kept: false,
        cleaned_up: false,
        pushed: false,
        merged: false,
    };
    let finish = |mut o: TryOutcome, code: i32| {
        o.code = code;
        o.ok = code == 0;
        o.total_ms = start.elapsed().as_millis() as u64;
        o
    };
    let skip_rest = |o: &mut TryOutcome, why: &str| {
        for id in std::iter::once("sandbox").chain(GATE_STEPS) {
            if !o.steps.iter().any(|s| s.id == id) {
                o.steps.push(Step::skip(id, why));
            }
        }
    };
    let (cs, cfg) = config_step(&opts.root);
    o.steps.push(cs);
    let Some(cfg) = cfg else {
        o.steps
            .push(Step::skip("doctor", "kojo.json must validate first"));
        skip_rest(&mut o, "preflight stopped");
        return finish(o, EXIT_TRY_STOP);
    };
    let t = Instant::now();
    let d = doctor(&opts.root).timed(t);
    let doctor_failed = d.status == StepStatus::Fail;
    o.steps.push(d);
    if doctor_failed {
        skip_rest(&mut o, "doctor must pass first");
        return finish(o, EXIT_TRY_STOP);
    }
    let t = Instant::now();
    let plan = match make_plan(&opts.root, &cfg) {
        Ok(p) => p,
        Err((detail, fix)) => {
            o.steps.push(
                Step::new("plan", StepStatus::Fail, EXIT_TRY_STOP, detail)
                    .with_fix(fix)
                    .timed(t),
            );
            skip_rest(&mut o, "no plan");
            return finish(o, EXIT_TRY_STOP);
        }
    };
    o.steps.push(
        Step::new(
            "plan",
            StepStatus::Pass,
            0,
            format!("{} from {}", plan.branch, plan.base_ref),
        )
        .timed(t),
    );
    o.plan = Some(plan.clone());
    if opts.dry_run {
        skip_rest(&mut o, "dry run");
        return finish(o, 0);
    }
    let t = Instant::now();
    let sb = match Sandbox::new(opts.keep) {
        Ok(s) => s,
        Err(e) => {
            o.steps.push(
                Step::new("sandbox", StepStatus::Fail, EXIT_TRY_UNKNOWN, e)
                    .with_fix("set TMPDIR to a writable folder and rerun kojo try")
                    .timed(t),
            );
            skip_rest(&mut o, "no sandbox");
            return finish(o, EXIT_TRY_UNKNOWN);
        }
    };
    o.sandbox_dir = Some(sb.dir.display().to_string());
    o.kept = opts.keep;
    match build(&sb, &opts.root, &plan) {
        Ok(detail) => o
            .steps
            .push(Step::new("sandbox", StepStatus::Pass, 0, detail).timed(t)),
        Err(e) => {
            o.steps.push(
                Step::new("sandbox", StepStatus::Fail, EXIT_TRY_UNKNOWN, e)
                    .with_fix("rerun with --keep to inspect the temp clone, and check git works in the repo")
                    .timed(t),
            );
            skip_rest(&mut o, "sandbox failed");
            let dir = sb.dir.clone();
            drop(sb);
            o.cleaned_up = !opts.keep && !dir.exists();
            return finish(o, EXIT_TRY_UNKNOWN);
        }
    }
    let body_file = sb.dir.join("pr-body.md");
    let body = pr_body_text(&plan.issue_key, &plan.branch, &plan.note_path);
    if let Err(e) = std::fs::write(&body_file, body) {
        o.steps.push(Step::new(
            "pr-body",
            StepStatus::Fail,
            gates::EXIT_PR_BODY,
            e.to_string(),
        ));
    }
    for g in gate_steps(
        &sb.repo(),
        &opts.root,
        &plan,
        &body_file,
        opts.exe.as_deref(),
    ) {
        if !o.steps.iter().any(|s| s.id == g.id) {
            o.steps.push(g);
        }
    }
    let dir = sb.dir.clone();
    drop(sb);
    o.cleaned_up = !opts.keep && !dir.exists();
    let failed = o.steps.iter().any(|s| s.status == StepStatus::Fail);
    let code = if failed {
        EXIT_TRY_FAIL
    } else if !opts.keep && dir.exists() {
        EXIT_TRY_UNKNOWN
    } else {
        0
    };
    finish(o, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::process::Command;

    fn cfg(v: Value) -> KojoConfig {
        KojoConfig::from_value(v, "kojo.json")
    }

    fn sh(dir: &Path, args: &[&str]) {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn repo_with(cfg_text: Option<&str>) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        sh(d.path(), &["init", "-q", "-b", "staging"]);
        std::fs::write(d.path().join("AGENTS.md"), "# Agents\n").unwrap();
        std::fs::create_dir_all(d.path().join("docs/decisions")).unwrap();
        std::fs::write(d.path().join("docs/decisions/README.md"), "# Decisions\n").unwrap();
        if let Some(c) = cfg_text {
            std::fs::write(d.path().join("kojo.json"), c).unwrap();
        }
        sh(d.path(), &["add", "-A"]);
        sh(d.path(), &["commit", "-q", "-m", "init"]);
        d
    }

    fn starter_on(base: &str) -> String {
        let mut v = crate::schema::starter();
        v["repo"]["defaultBaseBranch"] = json!(base);
        v["repo"]["issueKeyPattern"] = json!("^ABC-[0-9]+$");
        serde_json::to_string_pretty(&v).unwrap()
    }

    fn ok_doctor(_: &Path) -> Step {
        Step::new("doctor", StepStatus::Pass, 0, "stub")
    }

    fn opts(root: &Path, keep: bool, dry_run: bool) -> TryOpts {
        TryOpts {
            root: root.into(),
            keep,
            dry_run,
            exe: None,
        }
    }

    #[test]
    fn issue_key_follows_pattern() {
        let c = cfg(json!({"repo": {"issueKeyPattern": "^ABC-[0-9]+$"}}));
        assert_eq!(sample_issue_key(&c).unwrap(), "ABC-0");
        let c = cfg(json!({"repo": {"issueKeyPattern": "^ABC-[1-9][0-9]*$"}}));
        assert_eq!(sample_issue_key(&c).unwrap(), "ABC-1");
        let c = cfg(json!({"repo": {"issueKeyPattern": "^[A-Z][A-Z0-9]+-[0-9]+$"}}));
        assert_eq!(sample_issue_key(&c).unwrap(), "TRY-1");
        assert_eq!(sample_issue_key(&cfg(json!({}))).unwrap(), "TRY-1");
        let c = cfg(json!({"repo": {"issueKeyPattern": "^[0-9]+$"}}));
        assert!(
            sample_issue_key(&c).is_err(),
            "fail closed when no key fits"
        );
    }

    #[test]
    fn note_path_avoids_protected_and_blocked() {
        let c = cfg(
            json!({"boundaries": {"protectedPaths": ["kojo-try.md"], "tier0EligiblePaths": ["docs/**"]}}),
        );
        assert_eq!(pick_note_path(&c), "docs/kojo-try.md");
        assert_eq!(pick_note_path(&cfg(json!({}))), "kojo-try.md");
    }

    #[test]
    fn generated_pr_body_passes_the_gate() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("b.md");
        std::fs::write(
            &f,
            pr_body_text("ABC-0", "kojo/ABC-0-kojo-try", "kojo-try.md"),
        )
        .unwrap();
        let r = gates::pr_body(&f, false, 40);
        assert_eq!(r.code, 0, "{}", r.text());
    }

    #[test]
    fn guard_probe_is_denied() {
        let s = guard_step(None, Path::new("/nonexistent"));
        assert_eq!(s.status, StepStatus::Warn, "{s:?}");
        assert_eq!(
            guard::decide(GUARD_PROBE, None, guard::Tamper::Ok).permission,
            guard::Permission::Deny
        );
    }

    #[test]
    fn missing_config_stops_with_fix() {
        let d = repo_with(None);
        let o = run(&opts(d.path(), false, false), &ok_doctor);
        assert_eq!(o.code, EXIT_TRY_STOP);
        assert!(!o.steps[0].fixes.is_empty());
        assert!(o.steps.iter().skip(1).all(|s| s.status == StepStatus::Skip));
    }

    #[test]
    fn invalid_config_stops_with_fix() {
        let d = repo_with(Some(
            r#"{"schemaVersion":"2.0.0","repo":{"allowAutoMerge":true}}"#,
        ));
        let o = run(&opts(d.path(), false, false), &ok_doctor);
        assert_eq!(o.code, EXIT_TRY_STOP);
        assert_eq!(o.steps[0].status, StepStatus::Fail);
        assert!(!o.steps[0].fixes.is_empty());
    }

    #[test]
    fn doctor_failure_stops() {
        let d = repo_with(Some(&starter_on("staging")));
        let bad = |_: &Path| Step::new("doctor", StepStatus::Fail, 1, "x").with_fix("y");
        let o = run(&opts(d.path(), false, false), &bad);
        assert_eq!(o.code, EXIT_TRY_STOP);
    }

    #[test]
    fn dry_run_creates_nothing() {
        let d = repo_with(Some(&starter_on("staging")));
        let o = run(&opts(d.path(), false, true), &ok_doctor);
        assert_eq!(o.code, 0, "{}", o.text());
        assert!(o.sandbox_dir.is_none());
        assert_eq!(o.plan.as_ref().unwrap().branch, "kojo/ABC-0-kojo-try");
    }

    #[test]
    fn full_run_passes_and_leaves_repo_untouched() {
        let d = repo_with(Some(&starter_on("staging")));
        let refs_before = crate::git::git_line(d.path(), &["for-each-ref"]);
        let o = run(&opts(d.path(), false, false), &ok_doctor);
        assert_eq!(o.code, 0, "{}", o.text());
        for id in GATE_STEPS {
            let s = o.steps.iter().find(|s| s.id == id).unwrap();
            assert_ne!(s.status, StepStatus::Fail, "{id}: {}", o.text());
        }
        assert!(o.cleaned_up);
        assert!(!Path::new(o.sandbox_dir.as_deref().unwrap()).exists());
        assert_eq!(
            crate::git::git_line(d.path(), &["for-each-ref"]),
            refs_before
        );
        assert_eq!(
            crate::git::git_line(d.path(), &["status", "--porcelain"]),
            ""
        );
        assert!(!o.pushed && !o.merged);
    }

    #[test]
    fn uncommitted_config_is_overlaid() {
        let d = repo_with(None);
        std::fs::write(d.path().join("kojo.json"), starter_on("staging")).unwrap();
        let o = run(&opts(d.path(), false, false), &ok_doctor);
        assert_eq!(o.code, 0, "{}", o.text());
        assert!(o
            .steps
            .iter()
            .any(|s| s.id == "sandbox" && s.detail.contains("overlaid")));
        assert_eq!(
            crate::git::git_line(d.path(), &["status", "--porcelain"]),
            "?? kojo.json"
        );
    }

    #[test]
    fn keep_leaves_sandbox() {
        let d = repo_with(Some(&starter_on("staging")));
        let o = run(&opts(d.path(), true, false), &ok_doctor);
        assert_eq!(o.code, 0, "{}", o.text());
        let dir = PathBuf::from(o.sandbox_dir.clone().unwrap());
        assert!(dir.join("repo").join("kojo-try.md").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn committed_symlink_note_never_writes_outside() {
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("victim.txt");
        std::fs::write(&target, "original\n").unwrap();
        let d = repo_with(Some(&starter_on("staging")));
        std::os::unix::fs::symlink(&target, d.path().join("kojo-try.md")).unwrap();
        sh(d.path(), &["add", "-A"]);
        sh(d.path(), &["commit", "-q", "-m", "symlink note"]);
        let o = run(&opts(d.path(), false, false), &ok_doctor);
        assert_ne!(o.code, 0, "{}", o.text());
        assert!(o.text().contains("symlink"), "{}", o.text());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "original\n");
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 1);
        assert!(o.cleaned_up);
    }

    #[cfg(unix)]
    #[test]
    fn sandbox_path_refuses_escapes() {
        let d = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(out.path(), d.path().join("docs")).unwrap();
        assert!(sandbox_path(d.path(), "docs/kojo-try.md").is_err());
        assert!(sandbox_path(d.path(), "../x.md").is_err());
        assert!(sandbox_path(d.path(), "/etc/passwd").is_err());
        assert!(sandbox_path(d.path(), "a/b/kojo-try.md").is_ok());
    }

    #[test]
    fn missing_base_stops() {
        let d = repo_with(Some(&starter_on("release")));
        let o = run(&opts(d.path(), false, false), &ok_doctor);
        assert_eq!(o.code, EXIT_TRY_STOP, "{}", o.text());
        assert!(o
            .steps
            .iter()
            .any(|s| s.id == "plan" && s.fixes[0].contains("git branch release")));
    }
}
