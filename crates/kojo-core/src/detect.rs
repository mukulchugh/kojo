//! Auto-detect a repo so `kojo init` asks only what it cannot see.

use crate::adapters::{self, Slot, CATALOG};
use crate::git;
use crate::schema::starter;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::Path;

/// One installed agent runtime and why Kojo thinks so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HarnessHit {
    pub kind: &'static str,
    pub label: &'static str,
    pub evidence: String,
}

/// Everything detection learned. Deterministic for a given repo and machine.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detection {
    pub root: String,
    pub repo_slug: Option<String>,
    pub vcs: &'static str,
    pub base_branch: String,
    pub has_staging: bool,
    pub languages: Vec<String>,
    pub package_manager: Option<String>,
    pub monorepo: bool,
    pub workspace_globs: Vec<String>,
    pub commands: Map<String, Value>,
    pub docs: Map<String, Value>,
    pub token_files: Vec<String>,
    pub component_libs: Vec<String>,
    pub migration_globs: Vec<String>,
    pub dark_theme: bool,
    pub preview_hint: Option<&'static str>,
    pub harnesses: Vec<HarnessHit>,
    pub notes: Vec<String>,
}

fn exists(root: &Path, rels: &[&str]) -> Option<String> {
    rels.iter()
        .find(|r| root.join(r).exists())
        .map(|r| (*r).to_string())
}

fn read(root: &Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_default()
}

fn on_path(bin: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
        .map(|p| p.display().to_string())
}

/// Repo files: tracked files in git, else a filesystem walk.
fn repo_files(root: &Path) -> Vec<String> {
    if let Some(f) = git::ls_files(root) {
        return f;
    }
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(".git" | "node_modules" | "target")
            )
        })
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            e.path()
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

/// Parse `owner/repo` and the host from a remote URL.
pub fn parse_remote(url: &str) -> Option<(String, String)> {
    let rx = Regex::new(r"^(?:git@|ssh://git@|https?://(?:[^@/]+@)?)([^/:]+)[:/]([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+?)(?:\.git)?/?$").expect("static regex");
    rx.captures(url.trim())
        .map(|c| (c[1].to_string(), c[2].to_string()))
}

/// Detect stack, commands, docs, design, migrations, VCS, preview hint and runtimes.
pub fn detect(root: &Path) -> Detection {
    let mut notes = Vec::new();
    let remote = git::git_line(root, &["remote", "get-url", "origin"]);
    let parsed = parse_remote(&remote);
    let vcs = parsed
        .as_ref()
        .and_then(|(host, _)| {
            adapters::catalog(Slot::Vcs)
                .find(|s| s.remote_hosts.iter().any(|h| host.contains(h)))
                .map(|s| s.kind)
        })
        .unwrap_or("git");
    if parsed.is_none() {
        notes.push(
            "No origin remote found: repo.name is a local placeholder. Set it to owner/repo."
                .into(),
        );
    }
    let has_ref = |r: &str| git::git_ok(root, &["rev-parse", "--verify", "--quiet", r]);
    let has_staging = has_ref("refs/remotes/origin/staging") || has_ref("refs/heads/staging");
    let base_branch = if has_staging {
        "staging".to_string()
    } else {
        let head = git::git_line(
            root,
            &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        );
        let b = head
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(String::from);
        let b = b.unwrap_or_else(|| {
            let cur = git::git_line(root, &["branch", "--show-current"]);
            if cur.is_empty() {
                "main".into()
            } else {
                cur
            }
        });
        notes.push(format!("No staging branch yet: base is {b}. Kojo PRs target staging; create it before the first run."));
        b
    };

    let mut commands = starter()["commands"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut set_cmd = |k: &str, v: String, force: bool| {
        if force || commands.get(k).is_none_or(Value::is_null) {
            commands.insert(k.into(), Value::String(v));
        }
    };
    let mut languages: Vec<String> = Vec::new();
    let mut pm: Option<String> = None;
    let mut monorepo = false;
    let mut workspace_globs: Vec<String> = Vec::new();

    let pkg_text = read(root, "package.json");
    if !pkg_text.is_empty() {
        let pkg: Value = serde_json::from_str(&pkg_text).unwrap_or_else(|_| {
            notes.push("package.json does not parse: JS commands left null.".into());
            json!({})
        });
        languages.push(
            if root.join("tsconfig.json").exists() {
                "typescript"
            } else {
                "javascript"
            }
            .into(),
        );
        let lock = [
            ("bun.lock", "bun"),
            ("bun.lockb", "bun"),
            ("pnpm-lock.yaml", "pnpm"),
            ("yarn.lock", "yarn"),
            ("package-lock.json", "npm"),
        ]
        .into_iter()
        .find(|(f, _)| root.join(f).exists())
        .map(|(_, m)| m)
        .unwrap_or("npm");
        pm = Some(lock.into());
        set_cmd("install", format!("{lock} install"), true);
        let empty = Map::new();
        let scripts = pkg
            .get("scripts")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        for (key, names) in [
            ("typecheck", &["typecheck", "type-check", "tsc"][..]),
            ("lint", &["lint"][..]),
            ("unitTest", &["test", "test:unit"][..]),
            ("integrationTest", &["test:integration"][..]),
            ("e2eTest", &["test:e2e", "e2e"][..]),
            ("a11yTest", &["test:a11y", "a11y"][..]),
            ("build", &["build"][..]),
        ] {
            if let Some(n) = names.iter().find(|n| scripts.contains_key(**n)) {
                set_cmd(key, format!("{lock} run {n}"), true);
            }
        }
        let ws = pkg
            .get("workspaces")
            .map(|w| w.get("packages").unwrap_or(w))
            .and_then(Value::as_array);
        if let Some(ws) = ws.filter(|w| !w.is_empty()) {
            monorepo = true;
            let mut g: Vec<String> = ws
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.starts_with('!'))
                .map(String::from)
                .collect();
            g.sort();
            g.dedup();
            workspace_globs = g;
        }
    }
    if exists(
        root,
        &["pnpm-workspace.yaml", "nx.json", "turbo.json", "lerna.json"],
    )
    .is_some()
    {
        monorepo = true;
    }
    let py = read(root, "pyproject.toml")
        + &read(root, "requirements.txt")
        + &read(root, "requirements-dev.txt");
    if !py.is_empty() {
        languages.push("python".into());
        let mgr = if root.join("uv.lock").exists() {
            "uv"
        } else if root.join("poetry.lock").exists() {
            "poetry"
        } else {
            "pip"
        };
        pm.get_or_insert_with(|| mgr.into());
        let pre = match mgr {
            "uv" => "uv run ",
            "poetry" => "poetry run ",
            _ => "",
        };
        let install = match mgr {
            "uv" => "uv sync".to_string(),
            "poetry" => "poetry install".to_string(),
            _ if root.join("requirements.txt").exists() => {
                "pip install -r requirements.txt".to_string()
            }
            _ => "pip install -e .".to_string(),
        };
        set_cmd("install", install, false);
        if py.contains("pytest") {
            set_cmd("unitTest", format!("{pre}pytest"), false);
        }
        if py.contains("ruff") {
            set_cmd("lint", format!("{pre}ruff check ."), false);
        }
        if py.contains("mypy") {
            set_cmd("typecheck", format!("{pre}mypy ."), false);
        }
    }
    if root.join("go.mod").exists() {
        languages.push("go".into());
        pm.get_or_insert_with(|| "go".into());
        set_cmd("build", "go build ./...".into(), false);
        set_cmd("lint", "go vet ./...".into(), false);
        set_cmd("unitTest", "go test ./...".into(), false);
    }
    if root.join("Cargo.toml").exists() {
        languages.push("rust".into());
        pm.get_or_insert_with(|| "cargo".into());
        set_cmd("build", "cargo build".into(), false);
        set_cmd(
            "lint",
            "cargo clippy --all-targets -- -D warnings".into(),
            false,
        );
        set_cmd("unitTest", "cargo test".into(), false);
        set_cmd("typecheck", "cargo check --all-targets".into(), false);
    }
    if languages.is_empty() {
        notes.push("No package.json, pyproject.toml, go.mod or Cargo.toml found: every command is null until the owner fills it.".into());
    }

    let mut docs = starter()["docs"].as_object().cloned().unwrap_or_default();
    let agents = exists(root, &["AGENTS.md", "CLAUDE.md"]);
    if agents.is_none() {
        notes.push(
            "No AGENTS.md yet: create one (the agent guide every station reads first).".into(),
        );
    }
    docs.insert(
        "agentsGuide".into(),
        json!(agents.unwrap_or_else(|| "AGENTS.md".into())),
    );
    docs.insert(
        "designGuide".into(),
        json!(exists(
            root,
            &["DESIGN.md", "docs/DESIGN.md", "docs/design.md"]
        )),
    );
    let dec = exists(root, &["docs/decisions", "docs/adr"]);
    if dec.is_none() {
        notes.push(
            "No decisions folder yet: create docs/decisions/README.md in the setup PR.".into(),
        );
    }
    let d = dec.unwrap_or_else(|| "docs/decisions".into());
    docs.insert(
        "decisionsIndex".into(),
        json!(exists(
            root,
            &[&format!("{d}/README.md"), &format!("{d}/index.md")]
        )),
    );
    docs.insert(
        "platformLimits".into(),
        json!(exists(root, &[&format!("{d}/platform-limits.md")])),
    );
    docs.insert("decisionsDir".into(), json!(d));
    docs.insert(
        "qualityFile".into(),
        json!(exists(root, &["quality.md", "docs/quality.md"])),
    );
    docs.insert(
        "prTemplate".into(),
        json!(exists(
            root,
            &[
                ".github/pull_request_template.md",
                ".github/PULL_REQUEST_TEMPLATE.md",
                ".gitlab/merge_request_templates/Default.md",
                "pull_request_template.md"
            ]
        )),
    );

    let files = repo_files(root);
    let tok_rx = Regex::new(r"(^|/)(globals|tokens?|theme|variables)\.(css|scss)$|(^|/)tailwind\.config\.(js|cjs|mjs|ts)$").expect("static regex");
    let mut token_files: Vec<String> = files
        .iter()
        .filter(|f| tok_rx.is_match(f))
        .cloned()
        .collect();
    token_files.sort();
    token_files.truncate(5);
    let lib_rx =
        Regex::new(r"^((?:[^/]+/)*?(?:packages/ui/src|components/ui))/").expect("static regex");
    let mut libs: Vec<String> = files
        .iter()
        .filter_map(|f| lib_rx.captures(f).map(|c| c[1].to_string()))
        .collect();
    libs.sort();
    libs.dedup();
    libs.truncate(5);
    let dark_rx =
        Regex::new(r"\.dark\b|prefers-color-scheme:\s*dark|data-theme").expect("static regex");
    let dark_theme = token_files.iter().any(|t| dark_rx.is_match(&read(root, t)));
    let mig_rx = Regex::new(r"^(.*?migrations)/").expect("static regex");
    let mut migration_globs: Vec<String> = files
        .iter()
        .filter_map(|f| mig_rx.captures(f).map(|c| format!("{}/**", &c[1])))
        .collect();
    migration_globs.sort();
    migration_globs.dedup();
    migration_globs.truncate(5);

    let preview_hint = adapters::catalog(Slot::Preview)
        .find(|s| s.config_files.iter().any(|f| root.join(f).exists()))
        .map(|s| s.kind);
    if let Some(p) = preview_hint {
        notes.push(format!(
            "Found {p} config: confirm the preview adapter and set preview.urlPattern."
        ));
    }

    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let mut harnesses = Vec::new();
    for s in CATALOG.iter().filter(|s| s.slot == Slot::Runtime) {
        let ev = s
            .detect_paths
            .iter()
            .find(|p| root.join(p).exists())
            .map(|p| format!("repo has {p}"))
            .or_else(|| {
                s.detect_bins
                    .iter()
                    .find_map(|b| on_path(b).map(|p| format!("{b} on PATH ({p})")))
            })
            .or_else(|| {
                let h = home.as_ref()?;
                s.detect_paths
                    .iter()
                    .find(|p| p.starts_with('.') && h.join(p).is_dir())
                    .map(|p| format!("~/{p} exists"))
            });
        if let Some(evidence) = ev {
            harnesses.push(HarnessHit {
                kind: s.kind,
                label: s.label,
                evidence,
            });
        }
    }

    Detection {
        root: root.display().to_string(),
        repo_slug: parsed.map(|(_, s)| s),
        vcs,
        base_branch,
        has_staging,
        languages,
        package_manager: pm,
        monorepo,
        workspace_globs,
        commands,
        docs,
        token_files,
        component_libs: libs,
        migration_globs,
        dark_theme,
        preview_hint,
        harnesses,
        notes,
    }
}

/// Answers to the onboarding interview (flags, prompts or an agent's JSON).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    pub team: Option<String>,
    pub owner: Option<String>,
    pub base: Option<String>,
    pub max_wip: Option<u64>,
    pub preview_url: Option<String>,
    pub runtime: Option<String>,
    pub vcs: Option<String>,
    pub tracker: Option<String>,
    pub preview: Option<String>,
    pub queue: Option<String>,
    pub signals: Option<String>,
}

/// One onboarding question: only what detection could not decide.
#[derive(Debug, Clone, Serialize)]
pub struct Question {
    pub id: &'static str,
    pub prompt: String,
    pub options: Vec<String>,
    pub default: String,
}

/// Detected default kind for a slot.
pub fn default_kind(det: &Detection, slot: Slot) -> String {
    match slot {
        Slot::Runtime => det
            .harnesses
            .first()
            .map(|h| h.kind)
            .unwrap_or("manual")
            .into(),
        Slot::Vcs => det.vcs.into(),
        Slot::Preview => det.preview_hint.unwrap_or("none").into(),
        other => other.default_kind().into(),
    }
}

/// The 5-choice interview: runtime, tracker, preview, guardrails, signals.
pub fn questions(det: &Detection) -> Vec<Question> {
    let found: Vec<&str> = det.harnesses.iter().map(|h| h.kind).collect();
    vec![
        Question {
            id: "runtime",
            prompt: format!(
                "Which agent runtime runs the stations?{}",
                if found.is_empty() {
                    String::new()
                } else {
                    format!(" (found: {})", found.join(", "))
                }
            ),
            options: adapters::kinds(Slot::Runtime)
                .into_iter()
                .map(String::from)
                .collect(),
            default: default_kind(det, Slot::Runtime),
        },
        Question {
            id: "tracker",
            prompt: "Where do work items live?".into(),
            options: adapters::kinds(Slot::Tracker)
                .into_iter()
                .map(String::from)
                .collect(),
            default: default_kind(det, Slot::Tracker),
        },
        Question {
            id: "preview",
            prompt: "Where does Witness prove each PR?".into(),
            options: adapters::kinds(Slot::Preview)
                .into_iter()
                .map(String::from)
                .collect(),
            default: default_kind(det, Slot::Preview),
        },
        Question {
            id: "base",
            prompt: format!(
                "Guardrails: which branch do PRs target? (WIP cap stays {} unless --max-wip)",
                crate::config::MAX_WIP_PRS
            ),
            options: {
                let mut o = vec![det.base_branch.clone()];
                for b in ["staging", "main"] {
                    if !o.iter().any(|x| x == b) {
                        o.push(b.into());
                    }
                }
                o
            },
            default: det.base_branch.clone(),
        },
        Question {
            id: "signals",
            prompt: "Which read-only production signals feed proactive cards?".into(),
            options: adapters::kinds(Slot::Signals)
                .into_iter()
                .map(String::from)
                .collect(),
            default: default_kind(det, Slot::Signals),
        },
    ]
}

fn ci_globs(vcs: &str) -> Vec<String> {
    adapters::find(Slot::Vcs, vcs)
        .map(|s| {
            s.ci_paths
                .iter()
                .map(|p| {
                    if p.ends_with('/') {
                        format!("{p}**")
                    } else {
                        (*p).to_string()
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn push_unique(v: &mut Value, item: &str) {
    if let Some(a) = v.as_array_mut() {
        if !a.iter().any(|x| x == item) {
            a.push(json!(item));
        }
    }
}

/// The folder name of the repo's main checkout. A second worktree has its own folder name, and
/// using it would make `kojo init` there propose a different repo.name than the one committed.
fn main_checkout_name(root: &Path) -> String {
    let common = crate::git::git_line(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let main = Path::new(&common)
        .parent()
        .filter(|_| common.ends_with("/.git"))
        .unwrap_or(root);
    main.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".into())
}

/// The `kojo.json` (schemaVersion 2.0.0) that `kojo init` would write.
pub fn propose(det: &Detection, ch: &Choices) -> Value {
    let mut cfg = starter();
    let mut notes = det.notes.clone();
    let name = main_checkout_name(Path::new(&det.root));
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_.-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    cfg["repo"]["name"] = json!(det
        .repo_slug
        .clone()
        .unwrap_or_else(|| format!("local/{safe}")));
    let handle_rx = Regex::new(r"^@?[A-Za-z0-9][A-Za-z0-9-]{0,38}$").expect("static regex");
    let handle = ch
        .owner
        .clone()
        .or_else(|| {
            det.repo_slug
                .as_ref()
                .and_then(|s| s.split('/').next().map(String::from))
        })
        .filter(|h| handle_rx.is_match(h));
    if handle.is_none() {
        notes.push("repo.ownerHandle is a placeholder: set the one person who merges.".into());
    }
    cfg["repo"]["ownerHandle"] = json!(handle.unwrap_or_else(|| "owner".into()));
    cfg["repo"]["defaultBaseBranch"] =
        json!(ch.base.clone().unwrap_or_else(|| det.base_branch.clone()));
    if let Some(t) = &ch.team {
        cfg["repo"]["issueKeyPattern"] = json!(format!("^{t}-[0-9]+$"));
    }
    if let Some(w) = ch.max_wip {
        cfg["repo"]["maxWipPrs"] = json!(w);
    }
    if !det.languages.is_empty() {
        cfg["repo"]["stack"] = json!({
            "languages": det.languages, "packageManager": det.package_manager,
            "monorepo": det.monorepo, "workspaceGlobs": det.workspace_globs,
        });
    }
    cfg["commands"] = Value::Object(det.commands.clone());
    cfg["docs"] = Value::Object(det.docs.clone());
    cfg["design"]["tokenSourcePaths"] = json!(det.token_files);
    cfg["design"]["componentLibraryPaths"] = json!(det.component_libs);
    cfg["boundaries"]["primitiveDirs"] = json!(det.component_libs);
    if det.dark_theme {
        cfg["design"]["themes"] = json!(["light", "dark"]);
    }

    let pick = |slot: Slot, given: &Option<String>| {
        given.clone().unwrap_or_else(|| default_kind(det, slot))
    };
    let kinds = [
        (Slot::Runtime, pick(Slot::Runtime, &ch.runtime)),
        (Slot::Vcs, pick(Slot::Vcs, &ch.vcs)),
        (Slot::Tracker, pick(Slot::Tracker, &ch.tracker)),
        (Slot::Preview, pick(Slot::Preview, &ch.preview)),
        (Slot::Queue, pick(Slot::Queue, &ch.queue)),
        (Slot::Signals, pick(Slot::Signals, &ch.signals)),
    ];
    let vcs = kinds[1].1.clone();
    // CI paths come from the chosen VCS host, never a fixed vendor.
    for key in ["protectedPaths", "tier0BlockedPaths"] {
        if let Some(a) = cfg["boundaries"][key].as_array_mut() {
            a.retain(|x| !x.as_str().unwrap_or("").starts_with(".github"));
        }
        for g in ci_globs(&vcs) {
            push_unique(&mut cfg["boundaries"][key], &g);
        }
    }
    for g in &det.migration_globs {
        push_unique(&mut cfg["boundaries"]["protectedPaths"], g);
        push_unique(&mut cfg["boundaries"]["tier0BlockedPaths"], g);
        push_unique(&mut cfg["boundaries"]["riskPaths"]["damage"], g);
    }
    let mut ad = Map::new();
    for (slot, kind) in &kinds {
        ad.insert(slot.name().into(), json!({"kind": kind}));
    }
    cfg["adapters"] = Value::Object(ad);
    let preview = kinds[3].1.clone();
    cfg["preview"]["provider"] = json!(preview);
    if preview != "none" && preview != "local-playwright" {
        let url = ch.preview_url.clone().unwrap_or_else(|| {
            notes.push("preview.urlPattern is a placeholder (preview.invalid): set the real preview URL with {pr} or {sha}.".into());
            "https://preview.invalid/{pr}".into()
        });
        cfg["preview"]["urlPattern"] = json!(url);
    } else if preview == "local-playwright" {
        cfg["preview"]["urlPattern"] = json!(ch
            .preview_url
            .clone()
            .unwrap_or_else(|| "http://localhost:3000".into()));
    }
    for (slot, kind) in &kinds {
        if adapters::find(*slot, kind).is_some_and(|s| s.needs_endpoint) {
            notes.push(format!(
                "adapters.{}.kind is {kind}: add a command or webhook before the first run.",
                slot.name()
            ));
        }
    }
    let mut nulls: Vec<&str> = det
        .commands
        .iter()
        .filter(|(_, v)| v.is_null())
        .map(|(k, _)| k.as_str())
        .collect();
    nulls.sort_unstable();
    if !nulls.is_empty() {
        notes.push(format!(
            "Commands left null (not found, never guessed; reported under What did not run): {}.",
            nulls.join(", ")
        ));
    }
    notes.push("Written by kojo init. Only the owner edits this file; kojo init --baseline fills ratchet.baseline.".into());
    cfg["notes"] = json!(notes);
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes() {
        assert_eq!(
            parse_remote("git@github.com:acme/app.git"),
            Some(("github.com".into(), "acme/app".into()))
        );
        assert_eq!(
            parse_remote("https://gitlab.example.com/acme/app"),
            Some(("gitlab.example.com".into(), "acme/app".into()))
        );
        assert_eq!(
            parse_remote("https://x-access-token@github.com/acme/app.git"),
            Some(("github.com".into(), "acme/app".into()))
        );
        assert_eq!(parse_remote(""), None);
    }

    #[test]
    fn proposal_is_valid_for_an_empty_dir() {
        let d = tempfile::tempdir().unwrap();
        let det = detect(d.path());
        let cfg = propose(
            &det,
            &Choices {
                tracker: Some("jira".into()),
                team: Some("ABC".into()),
                ..Default::default()
            },
        );
        let errs = crate::config::validate_value(&cfg);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(cfg["adapters"]["tracker"]["kind"], "jira");
        assert_eq!(cfg["repo"]["issueKeyPattern"], "^ABC-[0-9]+$");
    }

    #[test]
    fn detects_node_and_rust() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("package.json"),
            r#"{"scripts":{"test":"vitest","lint":"eslint ."},"workspaces":["apps/*"]}"#,
        )
        .unwrap();
        std::fs::write(d.path().join("pnpm-lock.yaml"), "").unwrap();
        std::fs::write(d.path().join("Cargo.toml"), "[workspace]").unwrap();
        let det = detect(d.path());
        assert_eq!(det.package_manager.as_deref(), Some("pnpm"));
        assert_eq!(det.commands["unitTest"], "pnpm run test");
        assert_eq!(det.commands["build"], "cargo build");
        assert!(det.monorepo);
        assert!(det.languages.contains(&"rust".to_string()));
    }

    #[test]
    fn five_questions() {
        let d = tempfile::tempdir().unwrap();
        let q = questions(&detect(d.path()));
        assert_eq!(
            q.iter().map(|q| q.id).collect::<Vec<_>>(),
            vec!["runtime", "tracker", "preview", "base", "signals"]
        );
    }
}
