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
    /// Tracker team key, 2 to 10 capitals or digits, for example ABC (issue keys ABC-123). Anything else is refused. Without it a repo with no tracker keeps an any-key pattern.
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
    /// The app repo Kojo works on: a git URL, a local path, or owner/name. Checked with
    /// git ls-remote before anything is written. Default: this repo's origin.
    #[arg(long)]
    pub app_repo: Option<String>,
    /// A tracker URL to check (API base or team page). Needed when the tracker is not none
    /// and has no webhook or command. Checked before anything is written.
    #[arg(long)]
    pub tracker_url: Option<String>,
    /// Write even when the app repo or tracker cannot be checked. Recorded in kojo.json notes.
    #[arg(long)]
    pub skip_reachability: bool,
    /// Install routine forms after writing: cron, claude-code, grok-bot, github-actions, or none.
    #[arg(long)]
    pub routines: Option<String>,
}

/// One reachability result: (ok, line, fix).
type Reach = (bool, String, String);

fn ask_text(prompt: &str, default: &str) -> String {
    let q = Question {
        id: "base",
        prompt: prompt.into(),
        options: vec![],
        default: default.into(),
    };
    ask(&q)
}

fn looks_like_owner_name(s: &str) -> bool {
    let parts: Vec<&str> = s.split('/').collect();
    parts.len() == 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
        && !s.starts_with('.')
}

/// Checks the app repo and the tracker before kojo init writes anything. Fills repo.name and
/// adapters.tracker.options.url in the proposal when they check out.
fn reach_checks(
    root: &Path,
    a: &InitArgs,
    interactive: bool,
    team: &mut Option<String>,
    proposed: &mut Value,
) -> Vec<Reach> {
    use kojo_core::preflight;
    use std::time::Duration;
    let mut out: Vec<Reach> = Vec::new();
    let origin = kojo_core::git::git_line(root, &["remote", "get-url", "origin"]);
    let mut app = a.app_repo.clone();
    if app.is_none() && interactive {
        let ans = ask_text(
            "App repo Kojo works on (git URL, local path or owner/name; blank = this checkout)",
            &origin,
        );
        if !ans.is_empty() {
            app = Some(ans);
        }
    }
    let app = app.or_else(|| (!origin.is_empty()).then(|| origin.clone()));
    match app {
        None => out.push((
            true,
            "app repo: this local checkout (no remote; kojo try and local gates only)".into(),
            String::new(),
        )),
        Some(spec) => {
            let local = Path::new(&spec).exists();
            let url = if !local && looks_like_owner_name(&spec) {
                let vcs = proposed["adapters"]["vcs"]["kind"]
                    .as_str()
                    .unwrap_or("git");
                adapters::find(Slot::Vcs, vcs)
                    .and_then(|s| s.remote_hosts.iter().find(|h| h.contains('.')))
                    .map(|h| format!("https://{h}/{spec}.git"))
            } else {
                Some(spec.clone())
            };
            match url {
                None => out.push((
                    false,
                    format!("app repo {spec}: owner/name needs a hosted vcs to build a URL"),
                    "pass --app-repo <full git URL or local path>".into(),
                )),
                Some(url) => match preflight::git_reachable(root, &url, Duration::from_secs(15)) {
                    Ok(n) => {
                        let name = if looks_like_owner_name(&spec) {
                            Some(spec.clone())
                        } else {
                            detect::parse_remote(&url).map(|x| x.1)
                        };
                        if let Some(n) = name {
                            proposed["repo"]["name"] = json!(n);
                        }
                        out.push((
                            true,
                            format!("app repo: {} answers ({n} branch(es))", redact(&url)),
                            String::new(),
                        ));
                    }
                    Err(e) => out.push((
                        false,
                        format!("app repo {} does not answer: {e}", redact(&url)),
                        "check the URL and this machine's git credentials, or pass --app-repo"
                            .into(),
                    )),
                },
            }
        }
    }
    let tracker = proposed["adapters"]["tracker"]["kind"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    if tracker == "none" {
        out.push((true, "tracker: none (PR-only)".into(), String::new()));
        return out;
    }
    // The team key was asked once, in run(); here it is only checked.
    match team.as_deref() {
        None => out.push((
            false,
            format!("tracker {tracker}: no team key"),
            "pass --team <KEY> (cards look like KEY-123)".into(),
        )),
        Some(k) if !team_key_ok(k) => out.push((
            false,
            format!("tracker team key {k} is not like ABC (2 to 10 capitals or digits)"),
            "pass --team <KEY>".into(),
        )),
        Some(_) => {}
    }
    let cmd = proposed["adapters"]["tracker"]["command"]
        .as_str()
        .map(String::from);
    let mut url = a.tracker_url.clone().or_else(|| {
        proposed["adapters"]["tracker"]["webhook"]
            .as_str()
            .map(String::from)
    });
    if url.is_none() && cmd.is_none() && interactive {
        let u = ask_text("Tracker URL to check (API base or team page)", "");
        if !u.is_empty() {
            url = Some(u);
        }
    }
    match (url, cmd) {
        (Some(u), _) if url_has_credentials(&u) => out.push((
            false,
            format!("tracker {tracker}: the URL carries credentials ({})", redact(&u)),
            "pass a URL without user:password or a token in it; keep credentials in the tracker's env vars".into(),
        )),
        (Some(u), _) => match preflight::reachable(&u, Duration::from_secs(8)) {
            Ok(d) => {
                proposed["adapters"]["tracker"]["options"]["url"] = json!(u);
                out.push((true, format!("tracker {tracker}: {d}"), String::new()));
            }
            Err(e) => out.push((
                false,
                format!("tracker {tracker}: {e}"),
                "check --tracker-url and the network".into(),
            )),
        },
        (None, Some(c)) if preflight::on_path(&c) => out.push((
            true,
            format!(
                "tracker {tracker}: command {} found",
                c.split_whitespace().next().unwrap_or("")
            ),
            String::new(),
        )),
        (None, Some(c)) => out.push((
            false,
            format!("tracker {tracker}: command {c} is not on PATH"),
            "install it or fix adapters.tracker.command".into(),
        )),
        (None, None) => out.push((
            false,
            format!("tracker {tracker}: nothing to check (no URL, webhook or command)"),
            "pass --tracker-url <API base or team page>".into(),
        )),
    }
    out
}

/// A tracker team key: 2 to 10 capitals or digits, starting with a capital.
pub fn team_key_ok(k: &str) -> bool {
    (2..=10).contains(&k.len())
        && k.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && k.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// user:password in the authority, or a token-like query parameter.
pub fn url_has_credentials(u: &str) -> bool {
    let after = u.split_once("://").map(|x| x.1).unwrap_or(u);
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return true;
    }
    let q = u
        .split_once('?')
        .map(|x| x.1)
        .unwrap_or("")
        .to_ascii_lowercase();
    q.split('&').any(|kv| {
        let k = kv.split('=').next().unwrap_or("");
        [
            "token",
            "access_token",
            "api_key",
            "apikey",
            "key",
            "secret",
            "password",
            "auth",
            "sig",
            "signature",
        ]
        .contains(&k)
    })
}

/// Hides user:password in a URL.
fn redact(u: &str) -> String {
    match (u.find("://"), u.find('@')) {
        (Some(s), Some(at)) if at > s => format!("{}***{}", &u[..s + 3], &u[at..]),
        _ => u.to_string(),
    }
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
    // Before init writes anything: is the checked state still untouched? (a re-sign needs it)
    let ticket = kojo_core::post_guard::init_ticket(&root);
    let out = Out {
        json: a.json,
        lines: Vec::new(),
    };
    // A team key is checked before anything else, whatever the tracker: it becomes the issue key
    // pattern every branch gate reads. With no --team a no-tracker repo keeps an any-key pattern.
    if let Some(t) = a.team.as_deref() {
        if !team_key_ok(t) {
            let mut out = out;
            out.line(format!(
                "ERROR --team {t} is not a team key (2 to 10 capitals or digits, like ABC)"
            ));
            let fix =
                "pass --team <KEY>, for example --team ABC (cards look like ABC-123)".to_string();
            out.line(format!("FIX: {fix}"));
            return out.finish(
                2,
                json!({"status": "error", "errors": [format!("--team {t} is not a team key")], "fixes": [fix]}),
            );
        }
    }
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
            // Asked once; re-asked only while the answer is not a valid key.
            for _ in 0..3 {
                let t = ask(&q).to_uppercase();
                if t.is_empty() {
                    break;
                }
                if team_key_ok(&t) {
                    ch.team = Some(t);
                    break;
                }
                eprintln!("  {t} is not a team key (2 to 10 capitals or digits, like ABC)");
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
    let creating = !path.exists();
    let mut team = ch.team.clone();
    let mut reach: Vec<Reach> = Vec::new();
    let mut proposed = detect::propose(&det, &ch);
    if creating {
        reach = reach_checks(&root, &a, interactive, &mut team, &mut proposed);
        if team != ch.team {
            ch.team = team.clone();
            let keep = proposed.clone();
            proposed = detect::propose(&det, &ch);
            proposed["repo"]["name"] = keep["repo"]["name"].clone();
            proposed["adapters"]["tracker"] = keep["adapters"]["tracker"].clone();
        }
        if a.skip_reachability && reach.iter().any(|r| !r.0) {
            if let Some(n) = proposed["notes"].as_array_mut() {
                n.push(json!("kojo init ran with --skip-reachability: the app repo or tracker was not reachable at setup. Run kojo doctor --station desk."));
            }
        }
    }
    let unreachable: Vec<&Reach> = reach.iter().filter(|r| !r.0).collect();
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
        // A rerun keeps the runtime the file names unless --runtime is given: the first run's own
        // hook files would otherwise change what detection finds.
        if let (None, Some(k)) = (&a.runtime, cur.pointer("/adapters/runtime")) {
            prop["adapters"]["runtime"] = k.clone();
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
            wire_mcp(&root, &mut out);
            install_skills(&root, &mut out);
            resign(&root, &ticket, &mut out);
            if a.routines.is_some() {
                install_routines(&root, a.routines.as_deref(), &mut out);
            }
        }
        return out.finish(
            0,
            json!({"status": "exists", "path": path.display().to_string(), "changes": changes, "diff": lines, "detected": detected, "questions": answers}),
        );
    }

    let next = vec![
        "kojo guard reset --repo .   (from your own terminal, once: starts the guard's record; a wired repo without one refuses every agent step)".to_string(),
        "kojo doctor            (every check prints one FIX line)".to_string(),
        format!(
            "kojo install --harness {} --source <kojo clone>/plugins/kojo-skills   (pinned skills; or in Claude Code: /plugin marketplace add <owner>/kojo, then /plugin install kojo-skills@kojo)",
            harness_for(
                proposed["adapters"]["runtime"]["kind"]
                    .as_str()
                    .unwrap_or("manual")
            )
        ),
        "open one tiny card and walk it from intake to a reviewed PR".to_string(),
    ];
    for r in &reach {
        out.line(format!(
            "{}  {}",
            if r.0 { "REACH" } else { "UNREACHABLE" },
            r.1
        ));
        if !r.0 {
            out.line(format!("FIX: {}", r.2));
        }
    }
    let reach_json: Vec<Value> = reach
        .iter()
        .map(|r| json!({"ok": r.0, "detail": r.1, "fix": r.2}))
        .collect();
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
    if !unreachable.is_empty() && !a.skip_reachability {
        out.line("ERROR the app repo or tracker could not be checked; nothing was written");
        out.line("FIX: fix the lines above and rerun, or pass --skip-reachability to write anyway (recorded in kojo.json notes)");
        return out.finish(1, json!({"status": "unreachable", "reach": reach_json, "detected": detected, "questions": answers}));
    }
    if !err_lines.is_empty() {
        for e in &err_lines {
            out.line(format!("ERROR {e}"));
        }
        out.line("FIX: rerun kojo init with flags that fix the errors above; nothing was written");
        return out.finish(1, json!({"status": "error", "errors": err_lines, "detected": detected, "questions": answers}));
    }
    write_stubs(&root, &mut proposed, &mut out);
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
    fold_baseline(&root, &path, &mut proposed, &mut out);
    wire_hooks(&root, &mut out);
    wire_mcp(&root, &mut out);
    install_skills(&root, &mut out);
    resign(&root, &ticket, &mut out);
    let routines_choice = choose_routines(
        &a,
        interactive,
        proposed["adapters"]["runtime"]["kind"]
            .as_str()
            .unwrap_or("manual"),
    );
    install_routines(&root, routines_choice.as_deref(), &mut out);
    for s in Slot::ALL {
        out.line(format!(
            "  {:<8} {}",
            s.name(),
            proposed["adapters"][s.name()]["kind"]
                .as_str()
                .unwrap_or(s.default_kind())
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
        json!({"status": "created", "reach": reach_json, "path": path.display().to_string(), "changes": pretty(&proposed).lines().count(), "detected": detected, "questions": answers, "config": proposed, "next": next}),
    )
}

/// The routine runtime to install: --routines, or asked, or none.
fn choose_routines(a: &InitArgs, interactive: bool, runtime: &str) -> Option<String> {
    if let Some(r) = &a.routines {
        return Some(r.clone());
    }
    let default = match runtime {
        "claude-code" => "claude-code",
        "grok" => "grok-bot",
        _ => "cron",
    };
    // Non-interactive: install the forms for this runtime (files only; --routines none skips).
    if !interactive {
        return Some(default.to_string());
    }
    let mut options: Vec<String> = kojo_core::routines::RUNTIMES
        .iter()
        .map(|s| s.to_string())
        .collect();
    options.push("none".into());
    let q = Question {
        id: "routines",
        prompt: "Install the 6 Kojo routine forms (files only; you schedule them)?".into(),
        options,
        default: default.into(),
    };
    Some(ask(&q))
}

fn install_routines(root: &Path, choice: Option<&str>, out: &mut Out) {
    match choice {
        None => out.line("note  routines not installed: kojo routines install <cron|claude-code|grok-bot|github-actions> (kojo doctor warns until then)"),
        Some("none") => out.line("note  routines skipped (--routines none); kojo doctor warns until they are installed"),
        Some(rt) => {
            let cfg = config::load(root).ok().map(|c| c.raw);
            match kojo_core::routines::install(root, rt, cfg.as_ref(), false) {
                Ok(p) => out.line(format!(
                    "ROUTINES wrote {} file(s) under {}/{rt}/ (files only; nothing is scheduled or pushed)",
                    p.len(),
                    kojo_core::routines::DIR
                )),
                Err(e) => {
                    out.line(format!("ERROR routines: {e}"));
                    out.line("FIX: kojo routines install <cron|claude-code|grok-bot|github-actions>");
                }
            }
        }
    }
}

fn runtimes(root: &Path) -> kojo_core::hooks::Runtimes {
    kojo_core::hooks::Runtimes::for_repo(root)
}

/// Installs the pinned skills for the repo's runtime and links them where it reads them, when a
/// skills plugin is reachable from this repo (the repo's plugins/ or KOJO_PLUGIN_DIR). Idempotent;
/// a skills plugin that is not here is not an error (an app repo has none).
fn install_skills(root: &Path, out: &mut Out) {
    let Some(p) = kojo_core::install::find_plugin(root) else {
        return;
    };
    let kind = kojo_core::config::load(root)
        .ok()
        .and_then(|c| {
            c.raw
                .pointer("/adapters/runtime/kind")
                .and_then(Value::as_str)
                .map(String::from)
        })
        .unwrap_or_default();
    let Some(h) = kojo_core::install::harness_for_runtime(&kind) else {
        return;
    };
    let r = kojo_core::install::install(&p, h, None, false);
    for l in r.lines.iter().filter(|l| !l.starts_with("FIX:")) {
        out.line(format!("SKILLS {l}"));
    }
    if r.code != 0 {
        out.line(format!(
            "note  skills not installed; run kojo install --harness {h} --source <kojo clone>/plugins/kojo-skills"
        ));
    }
}

/// Outside a hook, the files init just wrote become the guard's checked state, so a re-run of
/// init (a new binary, a refreshed pin) does not lock the next agent step. Other changes stay locked.
fn resign(root: &Path, ticket: &kojo_core::post_guard::InitTicket, out: &mut Out) {
    match kojo_core::post_guard::resign_after_init(root, ticket) {
        Ok(true) => out.line("GUARD  re-signed the checked state for the files init wrote"),
        Ok(false) => {}
        Err(why) => out.line(format!(
            "GUARD  not re-signed ({why}); if the guard locks the next agent step, review the change and run kojo guard reset --repo . from your own terminal"
        )),
    }
}

fn wire_mcp(root: &Path, out: &mut Out) {
    let exe = match std::env::current_exe() {
        Ok(e) => e.to_string_lossy().to_string(),
        Err(e) => {
            out.line(format!("ERROR mcp: cannot find the kojo binary ({e})"));
            return;
        }
    };
    let files = runtimes(root).mcp_files(root);
    match kojo_core::hooks::wire_mcp(root, &exe, &files) {
        Ok(c) if c.is_empty() => out.line("MCP   kojo mcp already wired"),
        Ok(c) => out.line(format!("WIRED kojo mcp (stdio) in {}", c.join(", "))),
        Err(e) => {
            out.line(format!("ERROR mcp: {e}"));
            out.line("FIX: add a kojo server running \"kojo mcp\" to .mcp.json and .cursor/mcp.json by hand");
        }
    }
}

/// Installer harness name for a runtime adapter kind.
fn harness_for(kind: &str) -> &str {
    match kind {
        "claude-code" | "cmux" => "claude",
        "manual" => "custom --target <dir>",
        "custom" => "custom --target <dir>",
        k => k,
    }
}

/// Stubs for the agent guide and the decisions folder kojo.json points at, when missing, so a
/// fresh init reaches doctor READY with no hand steps. Never overwrites.
fn write_stubs(root: &Path, proposed: &mut Value, out: &mut Out) {
    const GUIDE: &str = "# Agent guide\n\nRead this first. Kojo stations read it before every card.\n\n## Commands\n\n- Test: (fill in)\n- Lint: (fill in)\n\n## Rules\n\n- Branches come from the base branch in kojo.json; PRs target it.\n- Only the owner merges.\n";
    const DECISIONS: &str = "# Decisions\n\nOne file per hard-to-reverse decision: what, why, alternatives rejected, source PR or card.\n";
    let mut made = Vec::new();
    if let Some(g) = proposed
        .pointer("/docs/agentsGuide")
        .and_then(Value::as_str)
    {
        let p = root.join(g);
        if !p.exists() && std::fs::write(&p, GUIDE).is_ok() {
            made.push(g.to_string());
        }
    }
    if let Some(d) = proposed
        .pointer("/docs/decisionsDir")
        .and_then(Value::as_str)
    {
        let p = root.join(d);
        if !p.exists()
            && std::fs::create_dir_all(&p).is_ok()
            && std::fs::write(p.join("README.md"), DECISIONS).is_ok()
        {
            made.push(format!("{d}/README.md"));
        }
        // The index the stub just wrote, so a re-run of init does not show a null-to-path diff.
        if proposed["docs"]["decisionsIndex"].is_null() && p.join("README.md").is_file() {
            proposed["docs"]["decisionsIndex"] = Value::String(format!("{d}/README.md"));
        }
    }
    if made.is_empty() {
        return;
    }
    if let Some(n) = proposed["notes"].as_array_mut() {
        n.retain(|x| {
            !x.as_str().is_some_and(|s| {
                s.starts_with("No AGENTS.md") || s.starts_with("No decisions folder")
            })
        });
    }
    out.line(format!(
        "STUB  {} (fill in and commit with kojo.json)",
        made.join(", ")
    ));
}

/// Captures ratchet.baseline right after kojo.json is created (what kojo init --baseline does).
fn fold_baseline(root: &Path, path: &Path, proposed: &mut Value, out: &mut Out) {
    match baseline::capture(root, proposed) {
        Ok((bl, _)) => {
            proposed["ratchet"]["baseline"] = bl;
            match std::fs::write(path, pretty(proposed)) {
                Ok(()) => out
                    .line("BASELINE captured ratchet.baseline (kojo init --baseline refreshes it)"),
                Err(e) => out.line(format!(
                    "note  baseline not saved ({e}); run kojo init --baseline"
                )),
            }
        }
        Err(e) => out.line(format!(
            "note  baseline not captured ({e}); commit once, then run kojo init --baseline"
        )),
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
    match kojo_core::hooks::wire(root, &runtimes(root)) {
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
