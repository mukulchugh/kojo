//! `kojo doctor`: one line per check, one FIX per problem. Exit 0 when nothing fails.

use kojo_core::adapters::{self, AdaptersConfig, Slot};
use kojo_core::{config, detect, git, guard, install, CONFIG_NAME};
use serde_json::{json, Value};
use std::path::Path;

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
                        "install {} or pick the runtime you use: kojo init --runtime <kind>",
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
    match std::env::current_exe().ok().map(|e| guard::tamper_state(&e)) {
        Some(guard::Tamper::Ok) => c.push(ok("guard", "kojo binary matches its pinned sha256")),
        Some(guard::Tamper::Mismatch) => c.push(fail("guard", "kojo binary does not match its pinned sha256 (tamper check)", "the owner reinstalls kojo and re-pins <exe>.sha256")),
        _ => c.push(warn("guard", "kojo binary is not pinned (no <exe>.sha256)", "the owner pins it: sha256sum \"$(command -v kojo)\" | cut -d' ' -f1 > \"$(command -v kojo).sha256\"")),
    }
    match install::find_plugin(root) {
        Some(p) => {
            let probs = install::verify_lock(&p);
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
        None => c.push(warn(
            "skills",
            "no skills plugin found from this repo",
            "kojo install --harness <name> --source <plugin dir>",
        )),
    }
    c
}

pub fn run(root: &Path, json_out: bool) -> i32 {
    let cs = checks(root);
    let failed = cs.iter().filter(|c| c.status == "fail").count();
    let warned = cs.iter().filter(|c| c.status == "warn").count();
    let code = i32::from(failed > 0);
    if json_out {
        let v: Vec<Value> = cs
            .iter()
            .map(|c| json!({"id": c.id, "status": c.status, "detail": c.detail, "fix": c.fix}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"ok": failed == 0, "code": code, "root": root.display().to_string(), "failed": failed, "warnings": warned, "checks": v})).unwrap_or_default()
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
        if failed == 0 {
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
