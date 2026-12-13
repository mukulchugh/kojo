//! `kojo init`: auto-detect, ask only what detection cannot decide, write kojo.json once.

use clap::Args;
use kojo_core::adapters::{self, Slot};
use kojo_core::detect::{self, Choices, Question};
use kojo_core::{baseline, config, diff, CONFIG_NAME};
use serde_json::{json, Value};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

#[derive(Args, Default)]
pub struct InitArgs {
    #[arg(long)]
    pub repo_root: Option<PathBuf>,
    /// Never prompt; use flags and detected defaults.
    #[arg(long)]
    pub non_interactive: bool,
    /// Machine output for agents (implies --non-interactive). Questions are listed so an agent can ask them in chat and rerun with flags.
    #[arg(long)]
    pub json: bool,
    /// Write nothing; print what would be written.
    #[arg(long)]
    pub dry_run: bool,
    /// Refresh ONLY ratchet.baseline in the existing kojo.json.
    #[arg(long)]
    pub baseline: bool,
    /// Tracker team key, for example ABC (issue keys ABC-123).
    #[arg(long)]
    pub team: Option<String>,
    /// The one human who merges.
    #[arg(long)]
    pub owner: Option<String>,
    /// Branch every PR targets.
    #[arg(long)]
    pub base: Option<String>,
    /// Open Kojo PR cap (1 to 5).
    #[arg(long)]
    pub max_wip: Option<u64>,
    /// Preview URL with {pr} or {sha}.
    #[arg(long)]
    pub preview_url: Option<String>,
    #[arg(long)]
    pub runtime: Option<String>,
    #[arg(long)]
    pub vcs: Option<String>,
    #[arg(long)]
    pub tracker: Option<String>,
    #[arg(long)]
    pub preview: Option<String>,
    #[arg(long)]
    pub queue: Option<String>,
    #[arg(long)]
    pub signals: Option<String>,
}

struct Out {
    json: bool,
    lines: Vec<String>,
}

impl Out {
    fn line(&mut self, s: impl Into<String>) {
        self.lines.push(s.into());
    }
    fn finish(self, code: i32, payload: Value) -> i32 {
        if self.json {
            let mut p = payload;
            p["code"] = json!(code);
            p["ok"] = json!(code == 0);
            println!("{}", serde_json::to_string_pretty(&p).unwrap_or_default());
        } else {
            for l in self.lines {
                println!("{l}");
            }
        }
        code
    }
}

fn pretty(v: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default())
}

fn bad_flag(out: Out, slot: Slot, kind: &str) -> i32 {
    let names = adapters::kinds(slot);
    let hint = kojo_core::report::closest(kind, names.iter().copied())
        .map(|c| format!(" (closest: {c})"))
        .unwrap_or_default();
    let mut out = out;
    out.line(format!(
        "ERROR --{} {kind} is not a known adapter{hint}",
        slot.name()
    ));
    let fix = format!(
        "use one of {}, or custom (then add a command or webhook in kojo.json)",
        names.join(", ")
    );
    out.line(format!("FIX: {fix}"));
    out.finish(2, json!({"status": "error", "errors": [format!("unknown {} adapter {kind}", slot.name())], "fixes": [fix]}))
}

fn ask(q: &Question) -> String {
    let mut stderr = std::io::stderr();
    let _ = writeln!(stderr, "? {}", q.prompt);
    let _ = writeln!(stderr, "  options: {}", q.options.join(", "));
    let _ = write!(stderr, "  [{}] > ", q.default);
    let _ = stderr.flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    let a = line.trim();
    if a.is_empty() {
        q.default.clone()
    } else if q.id == "base" || q.options.iter().any(|o| o == a) {
        a.to_string()
    } else {
        let _ = writeln!(stderr, "  not an option, using {}", q.default);
        q.default.clone()
    }
}

pub fn run(a: InitArgs) -> i32 {
    let root = crate::resolve_root(a.repo_root.as_deref());
    let out = Out {
        json: a.json,
        lines: Vec::new(),
    };
    if a.baseline {
        return run_baseline(&root, &a, out);
    }
    for (slot, v) in [
        (Slot::Runtime, &a.runtime),
        (Slot::Vcs, &a.vcs),
        (Slot::Tracker, &a.tracker),
        (Slot::Preview, &a.preview),
        (Slot::Queue, &a.queue),
        (Slot::Signals, &a.signals),
    ] {
        if let Some(k) = v {
            if adapters::find(slot, k).is_none() {
                return bad_flag(out, slot, k);
            }
        }
    }
    let det = detect::detect(&root);
    let mut ch = Choices {
        team: a.team.clone(),
        owner: a.owner.clone(),
        base: a.base.clone(),
        max_wip: a.max_wip,
        preview_url: a.preview_url.clone(),
        runtime: a.runtime.clone(),
        vcs: a.vcs.clone(),
        tracker: a.tracker.clone(),
        preview: a.preview.clone(),
        queue: a.queue.clone(),
        signals: a.signals.clone(),
    };
    let qs = detect::questions(&det);
    let interactive = !a.non_interactive
        && !a.json
        && std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal();
    let path = root.join(CONFIG_NAME);
    if interactive && !path.exists() {
        eprintln!(
            "kojo init: detected {} ({}), vcs {}, base {}.",
            det.languages.join("+").chars().take(60).collect::<String>(),
            det.package_manager
                .clone()
                .unwrap_or_else(|| "no package manager".into()),
            det.vcs,
            det.base_branch
        );
        for q in &qs {
            let slot = match q.id {
                "runtime" => &mut ch.runtime,
                "tracker" => &mut ch.tracker,
                "preview" => &mut ch.preview,
                "base" => &mut ch.base,
                "signals" => &mut ch.signals,
                _ => continue,
            };
            if slot.is_none() {
                *slot = Some(ask(q));
            }
        }
        if ch.tracker.as_deref().is_some_and(|t| t != "none") && ch.team.is_none() {
            let q = Question {
                id: "base",
                prompt: "Tracker team key (for example ABC, blank to keep any key)".into(),
                options: vec![],
                default: String::new(),
            };
            let t = ask(&q);
            if !t.is_empty() {
                ch.team = Some(t.to_uppercase());
            }
        }
    }
    let answers: Vec<Value> = qs
        .iter()
        .map(|q| {
            let ans = match q.id {
                "runtime" => ch.runtime.clone(),
                "tracker" => ch.tracker.clone(),
                "preview" => ch.preview.clone(),
                "base" => ch.base.clone(),
                "signals" => ch.signals.clone(),
                _ => None,
            };
            json!({"id": q.id, "prompt": q.prompt, "options": q.options, "default": q.default, "answer": ans.unwrap_or_else(|| q.default.clone()), "flag": format!("--{}", q.id)})
        })
        .collect();
    let proposed = detect::propose(&det, &ch);
    let errs = config::validate_value(&proposed);
    let err_lines: Vec<String> = errs
        .iter()
        .filter(|e| e.is_error())
        .map(|e| format!("{}: {} | FIX: {}", e.path, e.msg, e.fix))
        .collect();
    let detected = serde_json::to_value(&det).unwrap_or(Value::Null);
    let mut out = out;

    if path.exists() {
        let cur: Value = match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        {
            Ok(v) => v,
            Err(e) => {
                out.line(format!("ERROR {}: unreadable ({e})", path.display()));
                out.line("FIX: kojo config   (prints one exact FIX line per problem); kojo init never overwrites");
                return out.finish(
                    1,
                    json!({"status": "error", "path": path.display().to_string(), "errors": [e]}),
                );
            }
        };
        let mut prop = proposed.clone();
        if let Some(n) = cur.get("notes") {
            prop["notes"] = n.clone();
        }
        if let Some(b) = cur.pointer("/ratchet/baseline") {
            prop["ratchet"]["baseline"] = b.clone();
        }
        if let (Some(s), Some(o)) = (cur.get("$schema"), prop.as_object()) {
            let mut m = serde_json::Map::new();
            m.insert("$schema".into(), s.clone());
            for (k, v) in o {
                m.insert(k.clone(), v.clone());
            }
            prop = Value::Object(m);
        }
        let (lines, changes) = diff::line_diff(&pretty(&cur), &pretty(&prop), 2);
        if changes == 0 {
            out.line(format!(
                "SAME  {} already matches what kojo init would write (changes: 0)",
                path.display()
            ));
        } else {
            out.line(format!("EXISTS {} (not overwritten). {changes} line(s) differ from what kojo init would write:", path.display()));
            for l in lines.iter().take(120) {
                out.line(format!("  {l}"));
            }
            if lines.len() > 120 {
                out.line(format!("  ... {} more diff lines", lines.len() - 120));
            }
            out.line("FIX: review the diff; the owner edits kojo.json by hand (kojo init never overwrites)");
        }
        if !a.dry_run {
            wire_hooks(&root, &mut out);
        }
        return out.finish(
            0,
            json!({"status": "exists", "path": path.display().to_string(), "changes": changes, "diff": lines, "detected": detected, "questions": answers}),
        );
    }

    let next = vec![
        "kojo init --baseline   (capture ratchet.baseline; the owner approves)".to_string(),
        "kojo doctor            (every check prints one FIX line)".to_string(),
        format!(
            "kojo install --harness {}   (pinned skills for your runtime)",
            harness_for(
                proposed["adapters"]["runtime"]["kind"]
                    .as_str()
                    .unwrap_or("manual")
            )
        ),
        "open one tiny card and walk it from intake to a reviewed PR".to_string(),
    ];
    if a.dry_run {
        out.line(format!(
            "DRY RUN  would write {} (schemaVersion {}):",
            path.display(),
            kojo_core::SCHEMA_VERSION
        ));
        out.line(pretty(&proposed).trim_end().to_string());
        for e in &err_lines {
            out.line(format!("ERROR {e}"));
        }
        return out.finish(
            i32::from(!err_lines.is_empty()),
            json!({"status": "would-create", "path": path.display().to_string(), "changes": pretty(&proposed).lines().count(), "detected": detected, "questions": answers, "config": proposed, "errors": err_lines, "next": next}),
        );
    }
    if !err_lines.is_empty() {
        for e in &err_lines {
            out.line(format!("ERROR {e}"));
        }
        out.line("FIX: rerun kojo init with flags that fix the errors above; nothing was written");
        return out.finish(1, json!({"status": "error", "errors": err_lines, "detected": detected, "questions": answers}));
    }
    if let Err(e) = std::fs::write(&path, pretty(&proposed)) {
        out.line(format!("ERROR cannot write {}: {e}", path.display()));
        out.line("FIX: make the repo root writable, then rerun kojo init");
        return out.finish(1, json!({"status": "error", "errors": [e.to_string()]}));
    }
    out.line(format!(
        "CREATED {} (schemaVersion {})",
        path.display(),
        kojo_core::SCHEMA_VERSION
    ));
    wire_hooks(&root, &mut out);
    for s in Slot::ALL {
        out.line(format!(
            "  {:<8} {}",
            s.name(),
            proposed["adapters"][s.name()]["kind"]
                .as_str()
                .unwrap_or("?")
        ));
    }
    if let Some(n) = proposed["notes"].as_array() {
        for x in n.iter().filter_map(Value::as_str) {
            out.line(format!("note  {x}"));
        }
    }
    out.line("next:");
    for n in &next {
        out.line(format!("  {n}"));
    }
    out.finish(
        0,
        json!({"status": "created", "path": path.display().to_string(), "changes": pretty(&proposed).lines().count(), "detected": detected, "questions": answers, "config": proposed, "next": next}),
    )
}

/// Installer harness name for a runtime adapter kind.
fn harness_for(kind: &str) -> &str {
    match kind {
        "claude-code" => "claude",
        "manual" => "custom --target <dir>",
        "custom" => "custom --target <dir>",
        k => k,
    }
}

fn run_baseline(root: &Path, a: &InitArgs, mut out: Out) -> i32 {
    let path = root.join(CONFIG_NAME);
    let mut cfg: Value = match std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => {
            out.line(format!("ERROR {}: {e}", path.display()));
            out.line("FIX: run kojo init first (writes kojo.json), then kojo init --baseline");
            return out.finish(1, json!({"status": "error", "errors": [e]}));
        }
    };
    let (bl, notes) = match baseline::capture(root, &cfg) {
        Ok(x) => x,
        Err(e) => {
            out.line(format!("COUNTS unknown: {e}"));
            out.line(
                "FIX: commit at least once inside a git repo, then rerun kojo init --baseline",
            );
            return out.finish(3, json!({"status": "error", "errors": [e]}));
        }
    };
    for (k, v) in bl["counts"].as_object().into_iter().flatten() {
        out.line(format!("{k:<22} {v}"));
    }
    out.line(format!("commit {}", bl["commitSha"].as_str().unwrap_or("")));
    for n in &notes {
        out.line(format!("note  {n}"));
    }
    if a.dry_run {
        out.line(format!(
            "DRY RUN  would update ONLY ratchet.baseline in {}",
            path.display()
        ));
        return out.finish(0, json!({"status": "baseline-dry-run", "path": path.display().to_string(), "baseline": bl, "notes": notes}));
    }
    let before = cfg.clone();
    match cfg.get_mut("ratchet").and_then(Value::as_object_mut) {
        Some(r) => {
            r.insert("baseline".into(), bl.clone());
        }
        None => {
            out.line("ERROR kojo.json has no ratchet object");
            out.line("FIX: kojo config   (fix the ratchet block first)");
            return out.finish(
                1,
                json!({"status": "error", "errors": ["no ratchet object"]}),
            );
        }
    }
    // Defense: everything except ratchet.baseline must be byte-identical.
    let mut a1 = before.clone();
    let mut b1 = cfg.clone();
    a1["ratchet"]["baseline"] = Value::Null;
    b1["ratchet"]["baseline"] = Value::Null;
    if a1 != b1 {
        out.line("ERROR refusing to write: more than ratchet.baseline would change");
        return out.finish(1, json!({"status": "error"}));
    }
    if let Err(e) = std::fs::write(&path, pretty(&cfg)) {
        out.line(format!("ERROR cannot write {}: {e}", path.display()));
        out.line("FIX: make kojo.json writable, then rerun");
        return out.finish(1, json!({"status": "error", "errors": [e.to_string()]}));
    }
    out.line(format!(
        "UPDATED ratchet.baseline in {} (nothing else changed)",
        path.display()
    ));
    out.finish(0, json!({"status": "baseline-updated", "path": path.display().to_string(), "baseline": bl, "notes": notes}))
}

/// Wires kojo guard (before each tool call) and kojo guard --post (after) into the repo's
/// agent runtime files. Only adds entries.
fn wire_hooks(root: &std::path::Path, out: &mut Out) {
    match kojo_core::hooks::wire(root) {
        Ok(c) if c.is_empty() => out.line("HOOKS kojo guard and kojo guard --post already wired"),
        Ok(c) => out.line(format!(
            "WIRED kojo guard (before) and kojo guard --post (after) in {}",
            c.join(", ")
        )),
        Err(e) => {
            out.line(format!("ERROR hooks: {e}"));
            out.line("FIX: wire PreToolUse kojo guard and PostToolUse kojo guard --post by hand, then run kojo doctor");
        }
    }
}
