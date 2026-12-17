//! `kojo doctor`: one line per check, one FIX per problem. Exit 0 when nothing fails.

use kojo_core::adapters::{self, AdaptersConfig, Slot};
use kojo_core::{config, detect, git, guard, install, CONFIG_NAME};
use serde_json::{json, Value};
use std::path::Path;
use std::path::PathBuf;

struct Check {
    id: &'static str,
    status: &'static str,
    detail: String,
    fix: Option<String>,
}

fn ok(id: &'static str, detail: impl Into<String>) -> Check {
    Check {
        id,
        status: "ok",
        detail: detail.into(),
        fix: None,
    }
}
fn warn(id: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    Check {
        id,
        status: "warn",
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}
fn fail(id: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    Check {
        id,
        status: "fail",
        detail: detail.into(),
        fix: Some(fix.into()),
    }
}

/// The harness name for the repo's runtime (None for a runtime kojo install does not know).
fn harness_of(root: &Path) -> Option<&'static str> {
    let kind = config::load(root).ok().and_then(|c| {
        c.raw
            .pointer("/adapters/runtime/kind")
            .and_then(Value::as_str)
            .map(String::from)
    })?;
    install::harness_for_runtime(&kind)
}

/// Checks the folder the skills actually went into (the harness install_target), and, when the
/// runtime reads another folder (link_target), that the skills are visible there too.
fn installed_skills_check(root: &Path, p: &install::Plugin) -> Check {
    let Some(h) = harness_of(root) else {
        return ok(
            "skills-installed",
            "this runtime has no skills folder to check",
        );
    };
    let (dir, link) = match install::skills_folders(p, h) {
        Ok(x) => x,
        Err(e) => {
            return warn(
                "skills-installed",
                e,
                format!(
                    "kojo install --harness {h} --source {} --target <skills folder>",
                    p.root.display()
                ),
            );
        }
    };
    let want = install::skill_names(&p.skills_dir()).len();
    match install::installed_count(&dir) {
        None => warn(
            "skills-installed",
            format!("no Kojo skills installed in {}", dir.display()),
            format!("kojo install --harness {h} --source {}", p.root.display()),
        ),
        Some(n) if n < want => warn(
            "skills-installed",
            format!("{n} of {want} skills installed in {}", dir.display()),
            format!("kojo install --harness {h} --source {}", p.root.display()),
        ),
        Some(n) => match link {
            Some(l) if !l.join(".kojo-installed.json").exists() && !skills_visible(&dir, &l) => {
                warn(
                    "skills-installed",
                    format!(
                        "{n} skills in {}, but {h} reads {}",
                        dir.display(),
                        l.display()
                    ),
                    format!(
                        "kojo install --harness {h} --source {}   (links them into {})",
                        p.root.display(),
                        l.display()
                    ),
                )
            }
            _ => ok(
                "skills-installed",
                format!("{n} skills installed in {}", dir.display()),
            ),
        },
    }
}

/// ~/.claude/skills when it holds Kojo skills (a kojo-* folder or link), or the marketplace
/// plugin folder when kojo-skills is installed there: skills installed outside this repo count.
fn claude_skills_folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let skills = home.join(".claude/skills");
    let has = std::fs::read_dir(&skills)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("kojo-"));
    if has {
        return Some(skills);
    }
    let plugins = home.join(".claude/plugins");
    let found = std::fs::read_dir(&plugins)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            let p = e.path();
            p.join("kojo-skills").is_dir()
                || std::fs::read_dir(&p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|x| x.file_name() == "kojo-skills")
        });
    found.then_some(plugins)
}

/// True when the link folder holds an entry for the first installed skill (a link or a copy).
fn skills_visible(dir: &Path, link: &Path) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .any(|e| link.join(e.file_name()).exists())
}

fn checks(root: &Path) -> Vec<Check> {
    let mut c = Vec::new();
    match git::toplevel(root) {
        Some(t) => c.push(ok("git", format!("git repo at {}", t.display()))),
        None => {
            c.push(fail(
                "git",
                format!("{} is not a git repo", root.display()),
                "git init && git add -A && git commit -m init",
            ));
        }
    }
    let head = git::git_line(root, &["rev-parse", "HEAD"]);
    if head.len() == 40 {
        c.push(ok("head", format!("HEAD {}", &head[..12])));
    } else {
        c.push(warn(
            "head",
            "no commit yet",
            "commit once so the baseline and gates have a base",
        ));
    }
    match kojo_core::hooks::check(root) {
        Ok(s) => {
            c.push(ok("hooks", s));
            for w in kojo_core::hooks::binary_warnings(root) {
                c.push(warn(
                    "hooks-binary",
                    w,
                    "the owner installs kojo as root: sudo install -m 0755 <kojo> /usr/local/bin/kojo, then runs kojo init from it",
                ));
            }
        }
        Err(e) => c.push(fail("hooks", e, "kojo init (or kojo install) wires PreToolUse kojo guard and PostToolUse kojo guard --post; the owner commits the change")),
    }
    let path = root.join(CONFIG_NAME);
    let cfg = match config::load(root) {
        Ok(cfg) => cfg,
        Err(_) => {
            c.push(fail(
                "config",
                format!("no readable kojo.json at {}", path.display()),
                "kojo init   (writes kojo.json, never overwrites)",
            ));
            return c;
        }
    };
    let errs = config::validate_value(&cfg.raw);
    let hard: Vec<_> = errs.iter().filter(|e| e.is_error()).collect();
    if hard.is_empty() {
        let ver = cfg.str("schemaVersion").unwrap_or("?");
        c.push(ok(
            "config",
            format!("kojo.json valid (schemaVersion {ver}), invariants hold"),
        ));
    } else {
        for e in &hard {
            c.push(fail(
                "config",
                format!("{}: {}", e.path, e.msg),
                e.fix.clone(),
            ));
        }
        return c;
    }
    for e in errs.iter().filter(|e| !e.is_error()) {
        c.push(warn(
            "config",
            format!("{}: {}", e.path, e.msg),
            e.fix.clone(),
        ));
    }
    let mut paths_ok = true;
    let mut empty_globs: Vec<String> = Vec::new();
    for e in config::check_repo_paths(&cfg.raw, root) {
        if e.path == "$.ratchet.baseline" || e.path == "$" {
            continue;
        }
        if e.is_error() {
            paths_ok = false;
            c.push(fail("paths", format!("{}: {}", e.path, e.msg), e.fix));
        } else {
            empty_globs.push(e.msg.split('"').nth(1).unwrap_or("").to_string());
        }
    }
    if paths_ok {
        c.push(ok("paths", "every declared doc and design path exists"));
    }
    if !empty_globs.is_empty() {
        let shown: Vec<&str> = empty_globs.iter().take(3).map(String::as_str).collect();
        let more = if empty_globs.len() > 3 {
            format!(" +{} more", empty_globs.len() - 3)
        } else {
            String::new()
        };
        c.push(warn(
            "paths",
            format!(
                "{} boundary glob(s) match nothing yet: {}{more}",
                empty_globs.len(),
                shown.join(", ")
            ),
            "fine for areas the repo does not have yet; otherwise fix the glob in kojo.json",
        ));
    }
    match cfg.get("ratchet.baseline") {
        Some(b) => c.push(ok(
            "baseline",
            format!(
                "captured at {} on {}",
                b["capturedAt"].as_str().unwrap_or("?"),
                &b["commitSha"].as_str().unwrap_or("?")
                    [..12.min(b["commitSha"].as_str().unwrap_or("?").len())]
            ),
        )),
        None => c.push(warn(
            "baseline",
            "ratchet.baseline not captured (ratchet checks diffs only)",
            "kojo init --baseline   (the owner approves the kojo.json change)",
        )),
    }
    let base = cfg.base_branch();
    let has_base = git::git_ok(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/origin/{base}"),
        ],
    ) || git::git_ok(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{base}"),
        ],
    );
    c.push(if has_base {
        ok("base", format!("base branch {base} exists"))
    } else {
        warn(
            "base",
            format!("base branch {base} not found locally or on origin"),
            format!("git branch {base} && git push origin {base}   (the owner creates it once)"),
        )
    });
    let (ad, derived) = AdaptersConfig::from_config(&cfg.raw);
    if !derived.is_empty() && cfg.get("adapters").is_none() {
        c.push(warn("adapters", "no adapters block (1.x file): zero-infra defaults in use", "rerun kojo init --dry-run and copy the adapters block into kojo.json with schemaVersion 2.0.0"));
    }
    let det = detect::detect(root);
    for slot in Slot::ALL {
        let a = ad.get(slot);
        let id = slot.name();
        let spec = adapters::find(slot, &a.kind);
        let missing_env: Vec<&String> = a
            .env_vars
            .iter()
            .filter(|v| std::env::var_os(v).is_none())
            .collect();
        let check = match spec {
            None => fail(
                "adapter",
                format!("{id}: unknown kind {}", a.kind),
                format!(
                    "set adapters.{id}.kind to one of {}",
                    adapters::kinds(slot).join(", ")
                ),
            ),
            Some(s) if s.needs_endpoint && a.command.is_none() && a.webhook.is_none() => fail(
                "adapter",
                format!("{id}: {} needs a command or webhook", a.kind),
                format!("add adapters.{id}.command or adapters.{id}.webhook"),
            ),
            Some(_) if !missing_env.is_empty() => warn(
                "adapter",
                format!(
                    "{id}: {} env var(s) not set: {}",
                    a.kind,
                    missing_env
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "export them in the runtime that runs Kojo (names only live in kojo.json)",
            ),
            Some(s)
                if slot == Slot::Runtime
                    && !s.detect_bins.is_empty()
                    && !det.harnesses.iter().any(|h| h.kind == s.kind) =>
            {
                warn(
                    "adapter",
                    format!("{id}: {} not detected on this machine", a.kind),
                    format!(
                        "install {} or edit kojo.json: set adapters.runtime.kind to the runtime you use",
                        s.label
                    ),
                )
            }
            Some(_) => ok("adapter", format!("{id}: {}, {}", a.kind, slot.purpose())),
        };
        c.push(check);
    }
    if cfg
        .str("preview.urlPattern")
        .is_some_and(|u| u.contains(".invalid"))
    {
        c.push(warn(
            "preview",
            "preview.urlPattern is a placeholder",
            "set preview.urlPattern to the real preview URL with {pr} or {sha}",
        ));
    }
    // One pin: the sha256 kojo init writes into the hook and MCP entries (no pin: the hooks
    // check above already fails).
    match std::env::current_exe()
        .ok()
        .map(|e| guard::tamper_state(&e, Some(root)))
    {
        Some(guard::Tamper::Ok) => c.push(ok(
            "guard",
            "this kojo binary matches the sha256 pinned in the hooks",
        )),
        Some(guard::Tamper::Mismatch) => c.push(fail(
            "guard",
            "this kojo binary does not match the sha256 pinned in the hooks (swapped or upgraded)",
            "kojo init (re-pins the hooks and MCP entry to this binary)",
        )),
        _ => {}
    }
    match kojo_core::hooks::git_pin_check(root) {
        Some(Ok(s)) => c.push(ok("git-pin", s)),
        Some(Err(e)) => c.push(fail("git-pin", e, "kojo init (re-pins git by absolute path and sha256)")),
        None if !kojo_core::hooks::pinned_shas(root).is_empty() => c.push(warn(
            "git-pin",
            "the hooks do not pin the git binary, so kojo runs the system git (never one found by PATH order)",
            "kojo init (pins git by absolute path and sha256)",
        )),
        None => {}
    }
    if kojo_core::post_guard::guard_not_started(root) {
        c.push(warn(
            "guard-start",
            "guard not started: this repo is wired for kojo but the guard has no record for it yet, so every agent step is refused",
            "kojo guard reset --repo .   (from your own terminal, after reviewing the listed home files)",
        ));
    }
    if !cfg!(target_os = "linux") {
        c.push(warn(
            "guard-procs",
            "the guard's process checks are Linux only: here it records no step agent, never sees a step in flight (so a reset from inside an agent step is not refused) and never flags a job a step left running",
            "run the Maker station on a Linux machine or VM when you need them (SETUP.md: Cloud agent VM); file checks, restores, pins and gates work here",
        ));
    }
    let links = kojo_core::post_guard::links_in_watched_home();
    if !links.is_empty() {
        c.push(warn(
            "home-links",
            format!(
                "files the guard watches are reached through a link: {}",
                links
                    .iter()
                    .map(|(p, to)| format!("{p} -> {to}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "fine if these are your own links (the guard keeps a link that was there when the state was last checked, and undoes a new or re-pointed one); otherwise remove the link and run kojo guard reset --repo . from your terminal",
        ));
    }
    if let Some((n, bytes, q)) = kojo_core::post_guard::quarantine_summary() {
        c.push(ok(
            "quarantine",
            format!(
                "the guard's quarantine holds {n} file(s), {} KB, at {} (copies taken before a restore; review them, then rm -rf that folder)",
                bytes.div_ceil(1024),
                q.display()
            ),
        ));
    }
    let missing = kojo_core::routines::missing(root);
    if missing.is_empty() {
        c.push(ok(
            "routines",
            "all 6 Kojo routines have an installed form under .kojo/routines/",
        ));
    } else {
        c.push(warn(
            "routines",
            format!("{} of 6 routines have no installed form: {}", missing.len(), missing.join(", ")),
            "kojo routines install <cron|claude-code|grok-bot|github-actions>   (writes files only; the owner schedules them)",
        ));
    }
    match kojo_core::hooks::mcp_check(root) {
        Ok(s) => c.push(ok("mcp", s)),
        Err(e) => c.push(warn(
            "mcp",
            e,
            "kojo init (wires kojo mcp into .mcp.json and .cursor/mcp.json)",
        )),
    }
    shellcheck_check(root, &mut c);
    match install::find_plugin(root) {
        Some(p) => {
            let probs = install::verify_lock(&p);
            if probs.is_empty() {
                c.push(installed_skills_check(root, &p));
            }
            c.push(if probs.is_empty() {
                ok(
                    "skills",
                    format!(
                        "skills.lock.json matches {} skills",
                        install::skill_names(&p.skills_dir()).len()
                    ),
                )
            } else {
                fail(
                    "skills",
                    format!("{} lock problem(s): {}", probs.len(), probs[0]),
                    "review the skill change, then the owner re-pins skills.lock.json",
                )
            });
        }
        None => c.push(match claude_skills_folder() {
            Some(d) => ok(
                "skills",
                format!("Kojo skills found in {} (installed outside this repo)", d.display()),
            ),
            None => warn(
                "skills",
                "no skills plugin found from this repo and no Kojo skills in ~/.claude/skills",
                "kojo install --harness claude --source <kojo clone>/plugins/kojo-skills   (or /plugin marketplace add mukulchugh/kojo, then /plugin install kojo-skills@kojo)",
            ),
        }),
    }
    c
}

/// Shellcheck: required (fail) in a repo that ships Kojo skills, a warning in a repo with shell
/// scripts, nothing otherwise. Never a quiet skip.
fn shellcheck_check(root: &Path, c: &mut Vec<Check>) {
    let has_skills = root.join("plugins").is_dir()
        && std::fs::read_dir(root.join("plugins"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|e| e.path().join("skills").is_dir());
    let shells = git::git_line(root, &["ls-files", "*.sh"]);
    if !has_skills && shells.is_empty() {
        return;
    }
    match kojo_core::lint::find_shellcheck(None) {
        Some(p) => c.push(ok("shellcheck", format!("shellcheck at {}", p.display()))),
        None if has_skills => c.push(fail(
            "shellcheck",
            "shellcheck is not installed; kojo lint skills fails without it",
            kojo_core::lint::shellcheck_fix(),
        )),
        None => c.push(warn(
            "shellcheck",
            "shellcheck is not installed and this repo has shell scripts",
            kojo_core::lint::shellcheck_fix(),
        )),
    }
}

/// Doctor as JSON (for the MCP server).
pub fn report_json(root: &Path) -> Value {
    let cs = checks(root);
    let failed = cs.iter().filter(|c| c.status == "fail").count();
    let v: Vec<Value> = cs
        .iter()
        .map(|c| json!({"id": c.id, "status": c.status, "detail": c.detail, "fix": c.fix}))
        .collect();
    json!({"ok": failed == 0, "root": root.display().to_string(), "failed": failed, "checks": v})
}

/// Per-station preflight as JSON. Err for an unknown station.
pub fn station_json(root: &Path, station: &str) -> Result<Value, String> {
    let cfg = config::load(root).ok().map(|c| c.raw);
    let rs = kojo_core::preflight::station(
        root,
        cfg.as_ref(),
        station,
        std::time::Duration::from_secs(8),
    )?;
    let blocked = rs.iter().filter(|r| r.required && !r.can).count();
    Ok(
        json!({"station": station, "ready": blocked == 0, "blocked": blocked, "reach": rs.iter().map(|r| r.to_json()).collect::<Vec<_>>()}),
    )
}

/// `kojo doctor --station <name>`: what the station can and cannot reach. Exit 1 when a
/// required capability is missing, 2 for an unknown station.
pub fn run_station(root: &Path, station: &str, json_out: bool) -> i32 {
    let v = match station_json(root, station) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ERROR {e}");
            return 2;
        }
    };
    let code = i32::from(v["blocked"].as_u64().unwrap_or(0) > 0);
    if json_out {
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        return code;
    }
    println!("preflight for {station} ({})", root.display());
    for r in v["reach"].as_array().into_iter().flatten() {
        let can = r["can"].as_bool().unwrap_or(false);
        let req = r["required"].as_bool().unwrap_or(false);
        let tag = match (can, req) {
            (true, _) => "can   ",
            (false, true) => "CAN'T ",
            (false, false) => "cannot",
        };
        println!(
            "{tag} {}{}",
            r["detail"].as_str().unwrap_or(""),
            if req { "" } else { " (optional)" }
        );
        if let Some(f) = r["fix"].as_str().filter(|_| !can) {
            println!("FIX: {f}");
        }
    }
    println!(
        "{}",
        if code == 0 {
            format!("READY  {station} can reach everything it needs")
        } else {
            format!(
                "NOT READY  {station} is missing {} required capability(ies)",
                v["blocked"]
            )
        }
    );
    code
}

pub fn run(root: &Path, json_out: bool) -> i32 {
    let cs = checks(root);
    let failed = cs.iter().filter(|c| c.status == "fail").count();
    let warned = cs.iter().filter(|c| c.status == "warn").count();
    let code = i32::from(failed > 0);
    // Every agent step is refused until the owner starts the guard, so READY alone would mislead.
    let guard_started = !cs.iter().any(|c| c.id == "guard-start");
    if json_out {
        let v: Vec<Value> = cs
            .iter()
            .map(|c| json!({"id": c.id, "status": c.status, "detail": c.detail, "fix": c.fix}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"ok": failed == 0, "code": code, "root": root.display().to_string(), "failed": failed, "warnings": warned, "guardStarted": guard_started, "checks": v})).unwrap_or_default()
        );
        return code;
    }
    for c in &cs {
        let tag = match c.status {
            "ok" => "ok  ",
            "warn" => "WARN",
            _ => "FAIL",
        };
        println!("{tag}  {:<9} {}", c.id, c.detail);
        if let Some(f) = c.fix.as_ref().filter(|_| c.status != "ok") {
            println!("FIX: {f}");
        }
    }
    println!(
        "{}",
        if failed == 0 && !guard_started {
            format!("READY (guard not started)  0 failed, {warned} warning(s); no agent step runs until you run kojo guard reset --repo . from your terminal")
        } else if failed == 0 {
            format!("READY  0 failed, {warned} warning(s)")
        } else {
            format!("NOT READY  {failed} failed, {warned} warning(s)")
        }
    );
    code
}

/// Doctor as one `kojo try` step: fail on any failed check, warn on warnings.
pub fn try_step(root: &Path) -> kojo_core::try_run::Step {
    use kojo_core::try_run::{Step, StepStatus};
    let cs = checks(root);
    let failed: Vec<&Check> = cs.iter().filter(|c| c.status == "fail").collect();
    let warned: Vec<&Check> = cs.iter().filter(|c| c.status == "warn").collect();
    let (status, code) = if !failed.is_empty() {
        (StepStatus::Fail, 1)
    } else if !warned.is_empty() {
        (StepStatus::Warn, 0)
    } else {
        (StepStatus::Pass, 0)
    };
    let first = failed
        .first()
        .or(warned.first())
        .map(|c| format!(": {} {}", c.id, c.detail))
        .unwrap_or_default();
    let mut s = Step::new(
        "doctor",
        status,
        code,
        format!(
            "{} checks, {} failed, {} warning(s){first}",
            cs.len(),
            failed.len(),
            warned.len()
        ),
    );
    s.fixes = failed
        .iter()
        .chain(warned.iter())
        .filter_map(|c| c.fix.clone())
        .collect();
    s
}
