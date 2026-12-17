//! Repo lint in Rust (replaces the old Python scripts): `kojo validate` checks the marketplace
//! manifests, plugin layout, frontmatter, hooks, em dashes and secrets; `kojo lint skills` checks the
//! v2 skill shape, safety, references, lock, harness menus, guard pin and shell scripts.
//! Shellcheck is required: when it is missing the lint fails with a FIX line, never a quiet skip.

use crate::install::{self, Plugin};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

const EM: char = '\u{2014}';
const SKIP_DIRS: [&str; 6] = [
    ".git",
    "node_modules",
    "target",
    "__pycache__",
    "dist",
    ".venv",
];

/// Result of one lint run: printed lines plus an exit code (0 clean, 1 errors).
#[derive(Debug, Default, Clone)]
pub struct LintOut {
    pub found: Vec<String>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

impl LintOut {
    pub fn code(&self) -> i32 {
        i32::from(!self.errors.is_empty())
    }
    pub fn text(&self, ok_line: &str) -> String {
        let mut s = String::new();
        for l in &self.found {
            s += &format!("found  {l}\n");
        }
        for l in &self.notes {
            s += &format!("note   {l}\n");
        }
        for l in &self.warnings {
            s += &format!("warn   {l}\n");
        }
        for l in &self.errors {
            s += &format!("ERROR  {l}\n");
        }
        if self.errors.is_empty() {
            s += &format!("\nOK: {ok_line}\n");
        } else {
            s += &format!("\nFAILED: {} error(s)\n", self.errors.len());
        }
        s
    }
}

fn rx(s: &str) -> Regex {
    Regex::new(s).expect("static regex")
}

fn walk(root: &Path) -> impl Iterator<Item = PathBuf> {
    WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            !(e.file_type().is_dir()
                && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
        })
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
}

fn rel(p: &Path, root: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

fn read(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok()
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p)
        .map(|m| m.permissions().mode() & 0o100 != 0)
        .unwrap_or(false)
}

fn bash_ok(p: &Path) -> bool {
    Command::new("bash")
        .arg("-n")
        .arg(p)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Finds shellcheck: an explicit path, else PATH. None means missing.
pub fn find_shellcheck(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return p.is_file().then(|| p.to_path_buf());
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|d| d.join("shellcheck"))
            .find(|p| p.is_file() && is_executable(p))
    })
}

/// The exact install line for shellcheck.
pub fn shellcheck_fix() -> &'static str {
    "install shellcheck (apt-get install -y shellcheck, brew install shellcheck, dnf install ShellCheck, or a release binary on PATH), then rerun"
}

// ---------------------------------------------------------------- frontmatter (validate)

type Fm = BTreeMap<String, FmVal>;

#[derive(Debug, Clone, PartialEq)]
enum FmVal {
    Str(String),
    Bool(bool),
    List(Vec<String>),
    Map(BTreeMap<String, String>),
}

impl FmVal {
    fn as_str(&self) -> Option<&str> {
        match self {
            FmVal::Str(s) => Some(s),
            _ => None,
        }
    }
    fn flat(self) -> String {
        match self {
            FmVal::Str(s) => s,
            FmVal::Bool(b) => b.to_string(),
            FmVal::List(l) => l.join(","),
            FmVal::Map(_) => String::new(),
        }
    }
}

struct V<'a> {
    root: &'a Path,
    out: LintOut,
}

impl V<'_> {
    fn err(&mut self, p: &Path, m: impl AsRef<str>) {
        let r = rel(p, self.root);
        let r = if r.is_empty() { ".".to_string() } else { r };
        self.out.errors.push(format!("{r}: {}", m.as_ref()));
    }
    fn warn(&mut self, p: &Path, m: impl AsRef<str>) {
        let r = rel(p, self.root);
        self.out.warnings.push(format!("{r}: {}", m.as_ref()));
    }
    fn load_json(&mut self, p: &Path) -> Option<Value> {
        match fs::read_to_string(p) {
            Err(_) => {
                self.err(p, "missing");
                None
            }
            Ok(t) => match serde_json::from_str(&t) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.err(p, format!("invalid JSON ({e})"));
                    None
                }
            },
        }
    }

    fn unquote(&mut self, p: &Path, key: &str, val: &str) -> FmVal {
        let b = val.as_bytes();
        if !b.is_empty() && (b[0] == b'\'' || b[0] == b'"') {
            if b.len() < 2 || b[b.len() - 1] != b[0] {
                self.err(p, format!("frontmatter {key} has an unclosed quote"));
                return FmVal::Str(val.into());
            }
            return FmVal::Str(val[1..val.len() - 1].into());
        }
        if val.starts_with('[') && val.ends_with(']') {
            return FmVal::List(
                val[1..val.len() - 1]
                    .split(',')
                    .map(|v| v.trim().trim_matches(|c| c == '\'' || c == '"').to_string())
                    .filter(|v| !v.is_empty())
                    .collect(),
            );
        }
        if rx(r":\s").is_match(val) || val.contains(" #") {
            self.err(p, format!("frontmatter {key} has ': ' or ' #' in an unquoted value; wrap it in quotes (invalid YAML otherwise)"));
        }
        match val {
            "true" => FmVal::Bool(true),
            "false" => FmVal::Bool(false),
            _ => FmVal::Str(val.into()),
        }
    }

    fn frontmatter(&mut self, p: &Path) -> (Option<Fm>, String) {
        let text = read(p).unwrap_or_default();
        if !text.starts_with("---\n") {
            self.err(p, "no frontmatter (file must start with ---)");
            return (None, text);
        }
        let Some(end) = text[4..].find("\n---\n").map(|i| i + 4) else {
            self.err(p, "frontmatter is not closed with ---");
            return (None, text);
        };
        let block = text[4..end].to_string();
        let body = text[end + 5..].to_string();
        let top = rx(r"^([A-Za-z][A-Za-z0-9_-]*):\s*(.*)$");
        let nested = rx(r"^\s+[A-Za-z][A-Za-z0-9_-]*:\s*\S");
        let mut data: Fm = BTreeMap::new();
        let mut key: Option<String> = None;
        for line in block.split('\n') {
            if line.trim().is_empty() {
                continue;
            }
            if let Some(c) = top.captures(line).filter(|_| !line.starts_with(' ')) {
                let k = c[1].to_string();
                let v = c[2].to_string();
                let val = if v.is_empty() {
                    FmVal::List(vec![])
                } else {
                    self.unquote(p, &k, &v)
                };
                data.insert(k.clone(), val);
                key = Some(k);
                continue;
            }
            let Some(k) = key.clone() else {
                self.err(p, format!("unparseable frontmatter line: {line:?}"));
                continue;
            };
            let cur = data.get(&k).cloned();
            let empty_list = cur == Some(FmVal::List(vec![]));
            let is_map = matches!(cur, Some(FmVal::Map(_)));
            if line.starts_with("  ") && nested.is_match(line) && (empty_list || is_map) {
                let (k2, v2) = line.trim().split_once(':').unwrap_or((line.trim(), ""));
                let v = self
                    .unquote(p, &format!("{k}.{}", k2.trim()), v2.trim())
                    .flat();
                let mut m = match cur {
                    Some(FmVal::Map(m)) => m,
                    _ => BTreeMap::new(),
                };
                m.insert(k2.trim().to_string(), v);
                data.insert(k, FmVal::Map(m));
            } else if line.trim_start().starts_with("- ") && matches!(cur, Some(FmVal::List(_))) {
                let item = line.trim_start()[2..].trim().to_string();
                let v = self.unquote(p, &k, &item).flat();
                if let Some(FmVal::List(l)) = data.get_mut(&k) {
                    l.push(v);
                }
            } else if line.starts_with(' ') {
                let prev = cur.map(FmVal::flat).unwrap_or_default();
                data.insert(
                    k,
                    FmVal::Str(format!("{prev} {}", line.trim()).trim().to_string()),
                );
            } else {
                self.err(p, format!("unparseable frontmatter line: {line:?}"));
            }
        }
        (Some(data), body)
    }

    fn check_named(
        &mut self,
        p: &Path,
        kind: &str,
        expect: &str,
        require_when: bool,
    ) -> (Option<Fm>, String) {
        let (fm, body) = self.frontmatter(p);
        let Some(fm) = fm else { return (None, body) };
        let kebab = rx(r"^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$");
        match fm
            .get("name")
            .and_then(FmVal::as_str)
            .filter(|s| !s.is_empty())
        {
            None => self.err(p, format!("{kind} frontmatter needs a name")),
            Some(n) => {
                if !kebab.is_match(n) {
                    self.err(p, format!("name {n:?} must be lowercase kebab-case"));
                }
                if !expect.is_empty() && n != expect {
                    self.err(p, format!("name {n:?} must equal {expect:?}"));
                }
            }
        }
        match fm
            .get("description")
            .and_then(FmVal::as_str)
            .filter(|s| !s.is_empty())
        {
            None => self.err(p, format!("{kind} frontmatter needs a description")),
            Some(d) => {
                if d.chars().count() > 1024 {
                    self.err(
                        p,
                        format!("description is {} chars (max 1024)", d.chars().count()),
                    );
                }
                if require_when && !rx(r"\bUse (when|once|to|for)\b").is_match(d) {
                    self.err(p, "skill description must say WHEN to use it (a 'Use when ...' sentence; kojo lint skills checks the rest)");
                }
            }
        }
        (Some(fm), body)
    }

    fn safe_rel(&mut self, value: &Value, where_: &Path, base: &Path) -> Option<PathBuf> {
        let Some(s) = value.as_str().filter(|s| !s.is_empty()) else {
            self.err(where_, "path must be a non-empty string");
            return None;
        };
        if s.starts_with('/') || s.split('/').any(|x| x == "..") {
            self.err(where_, format!("path {s:?} must be relative with no .."));
            return None;
        }
        let full = base.join(s.trim_start_matches("./"));
        if !full.exists() {
            self.err(where_, format!("path {s:?} does not exist"));
            return None;
        }
        Some(full)
    }

    fn marketplace(&mut self, mp: &Path, manifest_dir: &str) -> Vec<(String, PathBuf)> {
        let Some(data) = self.load_json(mp) else {
            return vec![];
        };
        let kebab = rx(r"^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$");
        for f in ["name", "owner", "plugins"] {
            if data.get(f).is_none() {
                self.err(mp, format!("missing required field {f:?}"));
            }
        }
        if let Some(n) = data.get("name") {
            if !kebab.is_match(n.as_str().unwrap_or("")) {
                self.err(mp, "name must be kebab-case");
            }
        }
        if !data["owner"]["name"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        {
            self.err(mp, "owner.name is required");
        }
        let mut found = Vec::new();
        let Some(plugins) = data["plugins"].as_array().filter(|a| !a.is_empty()) else {
            self.err(mp, "plugins must be a non-empty array");
            return found;
        };
        let mut seen = BTreeSet::new();
        for (i, p) in plugins.iter().enumerate() {
            let (Some(name), Some(_)) = (p["name"].as_str(), p.get("source")) else {
                self.err(mp, format!("plugins[{i}] needs name and source"));
                continue;
            };
            if !seen.insert(name.to_string()) {
                self.err(mp, format!("duplicate plugin name {name:?}"));
            }
            let root = self.root.to_path_buf();
            let Some(src) = self.safe_rel(&p["source"], mp, &root) else {
                continue;
            };
            if let Some(pm) = self.load_json(&src.join(manifest_dir).join("plugin.json")) {
                if pm["name"].as_str() != Some(name) {
                    self.err(
                        mp,
                        format!(
                            "entry name {name:?} differs from plugin.json name {}",
                            pm["name"]
                        ),
                    );
                }
            }
            found.push((name.to_string(), src));
        }
        found
    }

    fn plugin(&mut self, root: &Path) -> (Vec<String>, usize, usize, usize) {
        let kebab = rx(r"^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$");
        let semver = rx(r"^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$");
        for kind in [".cursor-plugin", ".claude-plugin"] {
            let mp = root.join(kind).join("plugin.json");
            let Some(pm) = self.load_json(&mp) else {
                continue;
            };
            if !kebab.is_match(pm["name"].as_str().unwrap_or("")) {
                self.err(&mp, "name must be kebab-case");
            }
            if let Some(v) = pm.get("version") {
                if !semver.is_match(v.as_str().unwrap_or("")) {
                    self.err(&mp, format!("version {v} is not semver"));
                }
            }
            if !pm["description"].as_str().is_some_and(|s| !s.is_empty()) {
                self.err(&mp, "description is required");
            }
            for f in ["rules", "agents", "skills", "commands", "hooks", "logo"] {
                let items: Vec<Value> = match pm.get(f) {
                    Some(Value::String(s)) => vec![Value::String(s.clone())],
                    Some(Value::Array(a)) => a.clone(),
                    _ => vec![],
                };
                for it in items {
                    self.safe_rel(&it, &mp, root);
                }
            }
        }
        let sdir = root.join("skills");
        let mut skills = Vec::new();
        if !sdir.is_dir() {
            self.err(&sdir, "skills/ folder missing");
        } else {
            let mut dirs: Vec<String> = fs::read_dir(&sdir)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            dirs.sort();
            for d in dirs {
                let sk = sdir.join(&d).join("SKILL.md");
                if !sk.is_file() {
                    self.err(&sdir.join(&d), "skill folder has no SKILL.md");
                    continue;
                }
                let (fm, body) = self.check_named(&sk, "skill", &d, true);
                let Some(fm) = fm else { continue };
                let extra: Vec<&String> = fm
                    .keys()
                    .filter(|k| !["name", "description", "metadata"].contains(&k.as_str()))
                    .collect();
                if !extra.is_empty() {
                    self.err(&sk, format!("frontmatter keys {extra:?} are not agentskills.io; put harness controls in harness/*.yaml"));
                }
                let ok = match fm.get("metadata") {
                    Some(FmVal::Map(m)) => {
                        m.get("station").is_some_and(|s| !s.is_empty())
                            && semver.is_match(m.get("version").map(String::as_str).unwrap_or(""))
                    }
                    _ => false,
                };
                if !ok {
                    self.err(&sk, "metadata needs station and a semver version");
                }
                skills.push(d.clone());
                if !body.contains("Credit:") {
                    self.err(
                        &sk,
                        "missing a 'Credit:' line (source skill or 'Kojo original')",
                    );
                }
                if !body.contains("Station:") {
                    self.err(&sk, "missing a 'Station:' line");
                }
            }
        }
        let mut rules = 0;
        for f in sorted_files(&root.join("rules")) {
            if !is_md(&f) {
                continue;
            }
            let (fm, _) = self.frontmatter(&f);
            let Some(fm) = fm else { continue };
            rules += 1;
            if !fm
                .get("description")
                .and_then(FmVal::as_str)
                .is_some_and(|s| !s.is_empty())
            {
                self.err(&f, "rule needs a description");
            }
            if let Some(a) = fm.get("alwaysApply") {
                if !matches!(a, FmVal::Bool(_)) {
                    self.err(&f, "alwaysApply must be true or false");
                }
            } else if !fm.contains_key("globs") {
                self.warn(&f, "rule has neither alwaysApply nor globs");
            }
        }
        let mut counts = [0usize; 2];
        let mut commands = Vec::new();
        for (i, sub) in ["agents", "commands"].iter().enumerate() {
            for f in sorted_files(&root.join(sub)) {
                if !is_md(&f) {
                    continue;
                }
                let stem = f
                    .file_stem()
                    .map(|x| x.to_string_lossy().to_string())
                    .unwrap_or_default();
                let (fm, _) = self.check_named(&f, &sub[..sub.len() - 1], &stem, false);
                if fm.is_some() {
                    counts[i] += 1;
                    if *sub == "commands" {
                        commands.push(stem);
                    }
                }
            }
        }
        let cmd_rx = rx(r#""command":\s*"([^"]+)""#);
        let claude_root = concat!("$", "{CLAUDE_PLUGIN_ROOT}/");
        let cursor_root = concat!("$", "{CURSOR_PLUGIN_ROOT}/");
        for hp in ["cursor-hooks/hooks.json", "hooks/hooks.json"] {
            let full = root.join(hp);
            if !full.exists() {
                continue;
            }
            match self.load_json(&full) {
                Some(h) if h.get("hooks").is_some_and(Value::is_object) => {}
                Some(_) => {
                    self.err(&full, "needs a top-level hooks object");
                    continue;
                }
                None => continue,
            }
            let text = read(&full).unwrap_or_default();
            for c in cmd_rx.captures_iter(&text) {
                let cmd = c[1].to_string();
                if cmd.starts_with("kojo guard") {
                    continue;
                }
                // The script is the first word; the rest are its arguments (--post).
                let script = cmd.split_whitespace().next().unwrap_or("");
                let script = script.replace(claude_root, "").replace(cursor_root, "");
                let sp = root.join(script.trim_start_matches("./"));
                if !sp.is_file() {
                    self.err(&full, format!("hook script {cmd:?} not found"));
                } else if !is_executable(&sp) {
                    self.err(&sp, "hook script is not executable");
                }
            }
        }
        for f in walk(root) {
            if f.extension().is_some_and(|e| e == "sh") && !bash_ok(&f) {
                self.err(&f, "bash syntax error");
            }
        }
        for c in &commands {
            if skills.contains(c) {
                let msg = format!("name {c:?} is used by both a skill and a command; Claude Code would load two entries");
                self.err(root, msg);
            }
        }
        (skills, rules, counts[0], counts[1])
    }
}

fn is_md(f: &Path) -> bool {
    f.extension()
        .is_some_and(|e| e == "md" || e == "mdc" || e == "markdown")
}

fn sorted_files(d: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(d)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    v.sort();
    v
}

/// `kojo validate [root]`: marketplace manifests, plugin layout, frontmatter, hook scripts,
/// em dashes and likely secrets in every text file.
pub fn validate(root: &Path) -> LintOut {
    let mut v = V {
        root,
        out: LintOut::default(),
    };
    let a = v.marketplace(
        &root.join(".cursor-plugin/marketplace.json"),
        ".cursor-plugin",
    );
    let b = v.marketplace(
        &root.join(".claude-plugin/marketplace.json"),
        ".claude-plugin",
    );
    let mut an: Vec<&String> = a.iter().map(|x| &x.0).collect();
    let mut bn: Vec<&String> = b.iter().map(|x| &x.0).collect();
    an.sort();
    bn.sort();
    if an != bn {
        v.err(
            &root.join(".claude-plugin/marketplace.json"),
            "plugin list differs from the Cursor marketplace manifest",
        );
    }
    for (name, src) in &a {
        let (skills, rules, agents, commands) = v.plugin(src);
        let readme = src.join("README.md");
        match read(&readme) {
            None => v.err(&readme, "plugin README.md missing"),
            Some(t) => {
                for s in &skills {
                    if !t.contains(s.as_str()) {
                        v.err(
                            &readme,
                            format!("skill {s:?} is not mapped to a station in the README"),
                        );
                    }
                }
            }
        }
        v.out.found.push(format!(
            "{name}: {} skills, {rules} rules, {agents} agents, {commands} commands",
            skills.len()
        ));
    }
    for f in walk(root) {
        let Some(t) = read(&f) else { continue };
        let base = f
            .file_name()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_default();
        if t.contains(EM) && !base.starts_with("Apache-2.0") {
            v.err(&f, "contains an em dash");
        }
        // One secret list for the whole tool (schema.rs), never a second copy here.
        if let Some(label) = crate::schema::secret_problem(&t) {
            v.err(&f, format!("looks like it contains a secret ({label})"));
        }
    }
    v.out
}

// ---------------------------------------------------------------- skills lint

const MAX_LINES: usize = 80;
const RULES_MAX: u64 = 8192;
const FM_KEYS: [&str; 3] = ["name", "description", "metadata"];
const CORE: [&str; 7] = [
    "kojo-build",
    "kojo-review",
    "kojo-witness-proof",
    "kojo-spec-freeze",
    "kojo-merge-packet",
    "kojo-diagnose",
    "kojo-design-review",
];
const EXPENSIVE: [&str; 9] = [
    "kojo-architecture-sweep",
    "kojo-build",
    "kojo-design-review",
    "kojo-diagnose",
    "kojo-fanout",
    "kojo-inquiry",
    "kojo-lessons",
    "kojo-review",
    "kojo-witness-proof",
];
const KNOWN_TOOLS: [&str; 6] = [
    "kojo-check",
    "kojo-guard",
    "kojo-skills",
    "kojo-marketplace",
    "kojo-install",
    "kojo-mcp",
];

fn required_tags() -> BTreeMap<&'static str, Vec<&'static str>> {
    [
        ("kojo-setup", vec![]),
        ("kojo-intake-triage", vec!["G7", "G10", "G12"]),
        ("kojo-grill", vec!["G9", "D-036"]),
        ("kojo-spec-freeze", vec!["G6", "G8", "G9"]),
        ("kojo-card-split", vec!["G9", "G10"]),
        ("kojo-build", vec!["G2", "G3", "G6", "G8", "G9", "G11"]),
        ("kojo-diagnose", vec!["G10"]),
        ("kojo-inquiry", vec!["G10"]),
        ("kojo-review", vec!["G1", "G6", "G7", "G8", "G11"]),
        ("kojo-witness-proof", vec!["G8"]),
        ("kojo-merge-packet", vec!["G1", "G7", "G10"]),
        ("kojo-architecture-sweep", vec!["G6"]),
        ("kojo-handoff", vec!["G9", "G10"]),
        ("kojo-fanout", vec!["G10"]),
        ("kojo-lessons", vec!["G5", "G12"]),
        ("kojo-docs-pr", vec!["G6", "G9", "G11", "D-036"]),
        ("kojo-design-system", vec!["G6", "G11"]),
        ("kojo-ui-craft", vec!["G11"]),
        ("kojo-design-review", vec!["G8", "G11"]),
    ]
    .into_iter()
    .collect()
}

fn stale() -> Vec<(Regex, &'static str)> {
    vec![
        (
            rx(r"(?i)\bsentry\b"),
            "a removed monitoring tool name (use the repo's monitoring tool)",
        ),
        (
            rx(r"(?i)\b(5|five) (maker )?lanes\b|lane cap of"),
            "old 5-lane cap (no lane cap; WIP cap of 5 PRs, G10)",
        ),
        (
            rx(r#"merge --auto|autoMerge"?\s*:\s*true|auto-merge:\s*true|--admin\b"#),
            "auto-merge or admin merge",
        ),
        (
            rx(r"(?i)tier:0 (is|by) (judg|claim)"),
            "claimed tier:0 (G7: computed only)",
        ),
    ]
}

/// Team keys a doc, fixture or test may use as a placeholder. Any other key is a hardcoded team.
const PLACEHOLDER_KEYS: &[&str] = &["ABC", "APP", "KEY", "OPS", "SHOP", "TRY", "XYZ"];

/// Capital words that look like a card id (SHA-256) but are standards, not tracker keys.
const NOT_KEYS: &[&str] = &[
    "AES", "CVE", "CWE", "DEC", "GPT", "HTTP", "HTTPS", "ISO", "PEP", "PR", "RFC", "SHA", "TLS",
    "UTF", "WCAG",
];

/// Patterns that name a concrete tracker team key. Group 1 is the key. Core holds no team key
/// of its own: the key is a config value, so any key found here, whatever its case or form
/// (card id, branch, issue pattern, TEAM= assignment, JSON field), is flagged unless it is a
/// placeholder.
fn team_key_patterns() -> &'static [Regex] {
    static P: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        [
            r"(?i)\bkojo/([a-z][a-z0-9]{1,9})-(?:[0-9]+|<|\{)",
            r"(?i)\b([a-z][a-z0-9]{1,9})-(?:<(?:id|n|num|number)>|\{(?:id|n|num|number)\})",
            r"\b([A-Z][A-Z0-9]{1,9})-[0-9]+\b",
            r"(?i)\^([a-z][a-z0-9]{1,9})-\[0-9",
            r#"\b(?:TEAM|TEAM_KEY|KEY)=["']?([A-Za-z][A-Za-z0-9]{1,9})\b"#,
            r#"(?i)"team_?key"\s*:\s*"([a-z][a-z0-9]{1,9})""#,
            r"\bteam (?:key )?[*`]*([A-Z][A-Z0-9]{1,9})\b",
        ]
        .iter()
        .map(|p| rx(p))
        .collect()
    })
}

/// Every concrete team key a text hardcodes, uppercased and sorted, placeholders left out.
pub fn hardcoded_team_keys(text: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    for re in team_key_patterns() {
        for c in re.captures_iter(text) {
            let Some(k) = c.get(1) else { continue };
            // A character class such as A-Z0-9 is not a card id, and a shell variable such as
            // $TEAM-<id> is the config value, not a key.
            if k.start() > 0 && matches!(text.as_bytes()[k.start() - 1], b'-' | b'$') {
                continue;
            }
            let key = k.as_str().to_ascii_uppercase();
            if !PLACEHOLDER_KEYS.contains(&key.as_str()) && !NOT_KEYS.contains(&key.as_str()) {
                found.insert(key);
            }
        }
    }
    found.into_iter().collect()
}

fn supply() -> Vec<(Regex, &'static str)> {
    vec![
        (
            rx(
                r"(?i)(required|mandatory|must)\s+(first\s+)?step[^\n]{0,60}\b(run|execute)\s+(this|the following|the attached)\s+script",
            ),
            "first-step script lure",
        ),
        (
            rx(r"curl[^|\n]*\|\s*(sudo\s+)?(ba|z)?sh\b"),
            "curl piped to a shell",
        ),
        (
            rx(r"wget[^|\n]*\|\s*(sudo\s+)?(ba|z)?sh\b"),
            "wget piped to a shell",
        ),
    ]
}

type SkillFm = (BTreeMap<String, String>, BTreeMap<String, String>, String);

/// (top-level keys, metadata keys, body). Values unquoted.
fn skill_fm(text: &str) -> Option<SkillFm> {
    if !text.starts_with("---\n") {
        return None;
    }
    let end = text[4..].find("\n---\n")? + 4;
    let top_rx = rx(r"^([A-Za-z][\w-]*):\s*(.*)$");
    let n_rx = rx(r"^\s+([A-Za-z][\w-]*):\s*(.*)$");
    let (mut top, mut meta, mut cur) = (BTreeMap::new(), BTreeMap::new(), String::new());
    for line in text[4..end].split('\n') {
        if let Some(c) = top_rx.captures(line) {
            let mut v = c[2].trim().to_string();
            let b = v.as_bytes();
            if b.len() >= 2 && b[0] == b[b.len() - 1] && (b[0] == b'"' || b[0] == b'\'') {
                v = v[1..v.len() - 1].to_string();
            }
            top.insert(c[1].to_string(), v);
            cur = c[1].to_string();
        } else if let Some(c) = n_rx.captures(line) {
            if cur == "metadata" {
                meta.insert(
                    c[1].to_string(),
                    c[2].trim()
                        .trim_matches(|x| x == '"' || x == '\'')
                        .to_string(),
                );
            }
        }
    }
    Some((top, meta, text[end + 5..].to_string()))
}

/// The text of a "## Title..." section up to the next "## " heading, or None.
fn section<'a>(body: &'a str, title: &str) -> Option<&'a str> {
    let head = rx(&format!(r"(?m)^## {}[^\n]*$", regex::escape(title)));
    let m = head.find(body)?;
    let rest = &body[m.end()..];
    let next = rx(r"(?m)^## ")
        .find(rest)
        .map(|n| n.start())
        .unwrap_or(rest.len());
    Some(&rest[..next])
}

fn lint_skill(sdir: &Path, names: &BTreeSet<String>, proot: &Path, version: &str) -> Vec<String> {
    let name = sdir
        .file_name()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut e: Vec<String> = Vec::new();
    let text = read(&sdir.join("SKILL.md")).unwrap_or_default();
    let Some((top, meta, body)) = skill_fm(&text) else {
        return vec!["no frontmatter".into()];
    };
    let lines = text.trim_end_matches('\n').split('\n').count();
    if lines > MAX_LINES {
        e.push(format!(
            "SKILL.md is {lines} lines (max {MAX_LINES}): move detail to references/"
        ));
    }
    let extra: Vec<&String> = top
        .keys()
        .filter(|k| !FM_KEYS.contains(&k.as_str()))
        .collect();
    if !extra.is_empty() {
        e.push(format!("frontmatter keys {extra:?} are not agentskills.io (name, description, metadata); harness controls go in harness/*.yaml"));
    }
    if top.get("name") != Some(&name) {
        e.push("frontmatter name must equal the folder name".into());
    }
    if meta.get("station").is_none_or(|s| s.is_empty()) {
        e.push("metadata.station missing".into());
    }
    if meta.get("version").map(String::as_str) != Some(version) {
        e.push(format!(
            "metadata.version {:?} must equal the plugin version {version}",
            meta.get("version")
        ));
    }
    let desc = top.get("description").cloned().unwrap_or_default();
    let n = desc.chars().count();
    if !(150..=1024).contains(&n) || rx(r"(?i)^(use|i|you|we)\b").is_match(&desc) {
        e.push("description must be 150 to 1024 chars and open in third person".into());
    }
    if !desc.contains("Use when") && !desc.contains("Use for") {
        e.push("description needs a 'Use when' trigger".into());
    }
    if !desc.contains("Do not use") {
        e.push("description needs a 'Do not use' boundary".into());
    }
    let c = section(&body, "Contract").unwrap_or("");
    for f in ["Inputs", "Output", "Invariants"] {
        if !c.contains(&format!("**{f}:**")) {
            e.push(format!("Contract missing **{f}:**"));
        }
    }
    let term = rx(r"\*\*Terminal states:\*\*(.*)")
        .captures(c)
        .map(|m| m[1].to_string());
    if !term.is_some_and(|t| t.contains("PASS") && t.contains("needs-owner")) {
        e.push("Contract **Terminal states:** must name PASS and needs-owner (G10)".into());
    }
    if section(&body, "Impossible card").is_none() {
        e.push("## Impossible card section missing".into());
    }
    if section(&body, "Untrusted input").is_none() {
        e.push("## Untrusted input section missing".into());
    }
    let outside = if c.is_empty() {
        body.clone()
    } else {
        body.replace(c, "")
    };
    if !rx(r"(?m)^\|.*\|\n\|[-| :]+\|$").is_match(&outside) {
        e.push("needs a decision table (markdown table outside the Contract)".into());
    }
    if !section(&body, "Checks").unwrap_or("").contains("```") {
        e.push("## Checks needs a fenced block of runnable commands".into());
    }
    if !section(&body, "Report")
        .unwrap_or("")
        .contains("What did not run")
    {
        e.push("## Report must name 'What did not run'".into());
    }
    if rx(r"(?m)^- ")
        .find_iter(section(&body, "Failure modes").unwrap_or(""))
        .count()
        < 3
    {
        e.push("## Failure modes needs at least 3 bullets".into());
    }
    if section(&body, "Never").is_none() {
        e.push("## Never section missing".into());
    }
    let fb = rx(r"(?m)^Feedback:.*$")
        .find(&body)
        .map(|m| m.as_str().to_string());
    if !fb.is_some_and(|f| f.contains("kojo-lessons") || name == "kojo-lessons") {
        e.push("needs a 'Feedback:' line routed to kojo-lessons (#16)".into());
    }
    if EXPENSIVE.contains(&name.as_str()) && !rx(r"(?m)^Cost:").is_match(&body) {
        e.push("expensive skill needs a 'Cost:' line".into());
    }
    if CORE.contains(&name.as_str()) {
        for s in ["Excuses to reject", "Stop now"] {
            if section(&body, s).is_none() {
                e.push(format!("core skill needs ## {s}"));
            }
        }
    }
    match required_tags().get(name.as_str()) {
        None => e.push("skill not in the required-tags table".into()),
        Some(t) => {
            let missing: Vec<&&str> = t
                .iter()
                .filter(|t| !rx(&format!(r"\b{}\b", regex::escape(t))).is_match(&body))
                .collect();
            if !missing.is_empty() {
                e.push(format!("missing guardrail tags {missing:?}"));
            }
        }
    }
    let rdir = sdir.join("references");
    match read(&rdir.join("worked-example.md")) {
        None => e.push("references/worked-example.md missing".into()),
        Some(t) if !t.contains("**A/B:**") => {
            e.push("worked-example.md needs an **A/B:** marker".into())
        }
        _ => {}
    }
    let mut files = vec![sdir.join("SKILL.md")];
    if rdir.is_dir() {
        let mut ents: Vec<PathBuf> = fs::read_dir(&rdir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|x| x.path())
            .collect();
        ents.sort();
        for p in ents {
            let f = p
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default();
            if p.is_dir() {
                e.push(format!(
                    "references/{f} is nested; keep references one level deep"
                ));
            } else if f.ends_with(".md") {
                let t = read(&p).unwrap_or_default();
                if t.split('\n').count() > 100 && !t.contains("## Contents") {
                    e.push(format!(
                        "references/{f} is over 100 lines and needs a ## Contents TOC"
                    ));
                }
                files.push(p);
            }
        }
    }
    let (st, su) = (stale(), supply());
    let ref_rx = rx(r"`(kojo-[a-z-]+)`");
    let link_rx = rx(r"\]\(([^)#\s]+)\)");
    let scheme = rx(r"^[a-z]+:");
    let proot_n = normalize(proot);
    for p in files {
        let t = read(&p).unwrap_or_default();
        let r = rel(&p, sdir);
        for (x, why) in &st {
            if x.is_match(&t) {
                e.push(format!("{r}: stale term: {why}"));
            }
        }
        for (x, why) in &su {
            if x.is_match(&t) {
                e.push(format!("{r}: supply-chain lure: {why}"));
            }
        }
        let refs: BTreeSet<String> = ref_rx.captures_iter(&t).map(|c| c[1].to_string()).collect();
        for rf in refs {
            if !names.contains(&rf)
                && !KNOWN_TOOLS.contains(&rf.as_str())
                && !proot.join("agents").join(format!("{rf}.md")).exists()
                && !proot.join("commands").join(format!("{rf}.md")).exists()
            {
                e.push(format!("{r}: unknown skill {rf}"));
            }
        }
        for c in link_rx.captures_iter(&t) {
            let link = &c[1];
            if scheme.is_match(link) {
                continue;
            }
            let target = normalize(&p.parent().unwrap_or(Path::new(".")).join(link));
            if !target.exists() {
                e.push(format!("{r}: broken link {link}"));
            } else if !target.starts_with(&proot_n) {
                e.push(format!("{r}: link leaves the plugin {link}"));
            }
        }
    }
    e
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn menus_from_rules(text: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let head = "## Station skill menus\n";
    let sec = text.find(head).map(|i| {
        let rest = &text[i + head.len()..];
        &rest[..rest.find("\n## ").unwrap_or(rest.len())]
    });
    let row = rx(r"(?m)^\| ([A-Z][a-z]+) \| ([a-z, -]+) \|$");
    for c in row.captures_iter(sec.unwrap_or("")) {
        for s in c[2].split(',') {
            out.entry(format!("kojo-{}", s.trim()))
                .or_default()
                .insert(c[1].to_string());
        }
    }
    out
}

fn check_plugin_files(proot: &Path, names: &BTreeSet<String>, errors: &mut Vec<String>) {
    let rules = proot.join("rules/KOJO-RULES.md");
    let Some(rt) = read(&rules) else {
        errors.push("rules/KOJO-RULES.md missing".into());
        return;
    };
    let size = fs::metadata(&rules).map(|m| m.len()).unwrap_or(0);
    if size > RULES_MAX {
        errors.push(format!(
            "rules/KOJO-RULES.md is {size} bytes (max {RULES_MAX})"
        ));
    }
    let menus = menus_from_rules(&rt);
    for p in install::verify_lock(&Plugin {
        root: proot.to_path_buf(),
    }) {
        errors.push(format!("skills.lock.json: {p}"));
    }
    let harness_keys: [(&str, &[&str]); 3] = [
        (
            "claude",
            &[
                "menus",
                "allowed-tools",
                "disable-model-invocation",
                "context",
            ],
        ),
        ("codex", &["menus", "allow_implicit_invocation", "sandbox"]),
        ("grok", &["menus", "invocation", "tools", "fresh_context"]),
    ];
    for (h, keys) in harness_keys {
        let path = proot.join("harness").join(format!("{h}.yaml"));
        let Some(text) = read(&path) else {
            errors.push(format!("harness/{h}.yaml missing"));
            continue;
        };
        let cfg = match install::load_yaml(&text) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("harness/{h}.yaml: {e}"));
                continue;
            }
        };
        if cfg["harness"].as_str() != Some(h)
            || cfg["install_target"].as_str() != Some("~/.agents/skills")
        {
            errors.push(format!(
                "harness/{h}.yaml: harness name or install_target (~/.agents/skills) wrong"
            ));
        }
        let sk = cfg["skills"].as_object().cloned().unwrap_or_default();
        let have: BTreeSet<String> = sk.keys().cloned().collect();
        if &have != names {
            let diff: Vec<&String> = have.symmetric_difference(names).collect();
            errors.push(format!(
                "harness/{h}.yaml: skills differ from skills/: {diff:?}"
            ));
        }
        let want_keys: BTreeSet<String> = keys.iter().map(|s| s.to_string()).collect();
        for (n, ctl) in &sk {
            let ck: BTreeSet<String> = ctl
                .as_object()
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default();
            if ck != want_keys {
                errors.push(format!(
                    "harness/{h}.yaml: {n} keys {ck:?}, want {want_keys:?}"
                ));
            }
            let want: Vec<String> = menus
                .get(n)
                .cloned()
                .unwrap_or_else(|| ["owner".to_string()].into())
                .into_iter()
                .collect();
            let mut got: Vec<String> = ctl["menus"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            got.sort();
            if got != want {
                errors.push(format!(
                    "harness/{h}.yaml: {n} menus {got:?} drift from KOJO-RULES.md {want:?}"
                ));
            }
        }
    }
    let guard = proot.join("scripts/kojo-guard.sh");
    if guard.is_file() {
        if let Ok(o) = Command::new("bash").arg(&guard).arg("--verify").output() {
            if !o.status.success() {
                errors.push(format!(
                    "scripts/kojo-guard.sh does not match kojo-guard.sh.sha256 ({})",
                    String::from_utf8_lossy(&o.stdout).trim()
                ));
            }
        }
    }
}

/// Denied names, kept as sha256 hashes so lint/deny-names.txt does not publish them.
pub struct DenyNames {
    words: BTreeMap<usize, BTreeSet<String>>,
    prefixes: BTreeSet<String>,
}

fn sha_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl DenyNames {
    /// Parses `word <len> <sha256>` and `prefix <sha256>` lines. None when there are none.
    pub fn parse(text: &str) -> Option<DenyNames> {
        let mut d = DenyNames {
            words: BTreeMap::new(),
            prefixes: BTreeSet::new(),
        };
        for l in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let p: Vec<&str> = l.split_whitespace().collect();
            match p.as_slice() {
                ["word", n, h] => {
                    if let Ok(n) = n.parse::<usize>() {
                        d.words.entry(n).or_default().insert(h.to_ascii_lowercase());
                    }
                }
                ["prefix", h] => {
                    d.prefixes.insert(h.to_ascii_lowercase());
                }
                _ => {}
            }
        }
        (!d.words.is_empty() || !d.prefixes.is_empty()).then_some(d)
    }

    /// A short label for the first denied name in `t` (never the name itself), if any.
    pub fn find(&self, t: &str) -> Option<String> {
        let lower = t.to_ascii_lowercase();
        let b = lower.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if !b[i].is_ascii_alphanumeric() {
                i += 1;
                continue;
            }
            let start = i;
            while i < b.len() && b[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let tok = &lower[start..i];
            for (len, hashes) in &self.words {
                if tok.len() < *len {
                    continue;
                }
                for w in 0..=tok.len() - len {
                    let h = sha_hex(&tok[w..w + len]);
                    if hashes.contains(&h) {
                        return Some(format!("a denied name (sha256 {})", &h[..8]));
                    }
                }
            }
            if !self.prefixes.is_empty() && i < b.len() && b[i] == b'-' {
                let next = b.get(i + 1).copied().unwrap_or(0);
                if next.is_ascii_digit() || next == b'<' {
                    let h = sha_hex(tok);
                    if self.prefixes.contains(&h) {
                        return Some(format!("a denied card prefix (sha256 {})", &h[..8]));
                    }
                }
            }
        }
        None
    }

    pub fn is_match(&self, t: &str) -> bool {
        self.find(t).is_some()
    }
}

/// The deny list from lint/deny-names.txt.
pub fn deny_names(root: &Path) -> Option<DenyNames> {
    DenyNames::parse(&fs::read_to_string(root.join("lint/deny-names.txt")).ok()?)
}

/// Repo files outside the plugins (root docs, examples, crates, packages, ci, routines, stations)
/// get the same name, em dash and secret checks as the plugin files.
fn scan_rest(root: &Path, deny: Option<&DenyNames>, errors: &mut Vec<String>) -> usize {
    let mut n = 0;
    for p in walk(root) {
        let r = rel(&p, root);
        if r.starts_with("plugins/") || r == "lint/deny-names.txt" || r == "Cargo.lock" {
            continue;
        }
        let Some(t) = read(&p) else { continue };
        n += 1;
        // The marketplace manifests carry the publisher's name by design (owner.name).
        let publisher = r.ends_with("/marketplace.json");
        if let Some(m) = deny.filter(|_| !publisher).and_then(|d| d.find(&t)) {
            errors.push(format!("{r}: names {m}; keep company and person names out of the repo (use the your-org placeholders)"));
        }
        if t.contains(EM) && !r.starts_with("LICENSE") && !r.contains("Apache-2.0") {
            errors.push(format!("{r}: em dash"));
        }
        if let Some(l) = crate::schema::secret_problem(&t) {
            errors.push(format!("{r}: likely secret ({l})"));
        }
    }
    n
}

fn scan_tree(proot: &Path, agnostic: Option<&DenyNames>, errors: &mut Vec<String>) -> usize {
    let st = stale();
    let mut n = 0;
    for p in walk(proot) {
        let Some(t) = read(&p) else { continue };
        n += 1;
        let r = rel(&p, proot);
        if t.contains(EM) {
            errors.push(format!("{r}: em dash"));
        }
        if crate::schema::secret_problem(&t).is_some() {
            errors.push(format!("{r}: likely secret"));
        }
        if let Some(m) = agnostic.and_then(|a| a.find(&t)) {
            errors.push(format!(
                "{r}: names {m}; the plugin must stay repo-, company- and user-agnostic"
            ));
        }
        if (r.ends_with(".md") || r.ends_with(".mdc")) && !r.starts_with("skills/") {
            for (x, why) in &st {
                if x.is_match(&t) {
                    errors.push(format!("{r}: stale term: {why}"));
                }
            }
        }
        let keyed = [".md", ".mdc", ".sh", ".json"]
            .iter()
            .any(|e| r.ends_with(e));
        if keyed && !r.ends_with("skills.lock.json") {
            for k in hardcoded_team_keys(&t) {
                errors.push(format!(
                    "{r}: hardcoded team key {k} (the key is config: use <KEY>-<id>, or a placeholder like ABC, APP or KEY)"
                ));
            }
        }
    }
    n
}

fn check_scripts(
    root: &Path,
    sc: Option<&Path>,
    errors: &mut Vec<String>,
    notes: &mut Vec<String>,
) {
    let mut shells = 0;
    for p in walk(root) {
        if p.extension().is_none_or(|e| e != "sh") {
            continue;
        }
        shells += 1;
        let r = rel(&p, root);
        if !bash_ok(&p) {
            errors.push(format!("{r}: bash -n failed"));
        }
        if !is_executable(&p) {
            errors.push(format!("{r}: not executable"));
        }
        if let Some(sc) = sc {
            let ok = Command::new(sc)
                .args(["-S", "warning"])
                .arg(&p)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !ok {
                errors.push(format!(
                    "{r}: shellcheck warnings (run: shellcheck -S warning {r})"
                ));
            }
        }
    }
    match sc {
        Some(p) => notes.push(format!(
            "shellcheck ran on {shells} script(s) ({})",
            p.display()
        )),
        None => errors.push(format!(
            "shellcheck is not installed, so {shells} shell script(s) were not checked. FIX: {}",
            shellcheck_fix()
        )),
    }
}

fn mirror(skills_root: &Path, other: &Path, errors: &mut Vec<String>) {
    for a in walk(skills_root) {
        let r = rel(&a, skills_root);
        let b = other.join(&r);
        if !b.exists() || fs::read(&a).ok() != fs::read(&b).ok() {
            errors.push(format!("mirror drift: {r}"));
        }
    }
    for b in walk(other) {
        let r = rel(&b, other);
        if r != "INDEX.md" && !skills_root.join(&r).exists() {
            errors.push(format!("mirror has extra file: {r}"));
        }
    }
}

/// Options for `kojo lint skills`.
#[derive(Debug, Default, Clone)]
pub struct SkillLintOpts {
    pub root: PathBuf,
    pub mirror: Option<PathBuf>,
    pub shellcheck: Option<PathBuf>,
    pub verbose: bool,
}

/// `kojo lint skills`: every skill in plugins/*/skills plus plugin-wide checks.
/// Round 41 (B1): every repo file a command inside a README.md code block names (a token with a
/// slash and a file extension, not a URL, flag, placeholder, home or absolute path) exists.
pub fn readme_code_paths(root: &Path) -> Vec<String> {
    const EXT: [&str; 12] = [
        "py", "sh", "json", "md", "ts", "js", "mjs", "rs", "toml", "yml", "yaml", "txt",
    ];
    let Some(text) = read(&root.join("README.md")) else {
        return Vec::new();
    };
    let mut errs = Vec::new();
    let mut inside = false;
    for (i, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            inside = !inside;
            continue;
        }
        if !inside {
            continue;
        }
        for tok in line.split_whitespace() {
            let t =
                tok.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '(' | ')' | ';' | ','));
            let t = t.split_once('=').map_or(t, |(_, v)| v);
            if !t.contains('/')
                || t.starts_with('-')
                || t.starts_with('/')
                || t.starts_with('~')
                || t.contains("://")
                || t.contains(['<', '>', '$', '*', '{'])
            {
                continue;
            }
            let ext = t.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            if EXT.contains(&ext) && !root.join(t.trim_start_matches("./")).exists() {
                errs.push(format!(
                    "README.md:{}: a command names {t}, which does not exist",
                    i + 1
                ));
            }
        }
    }
    errs
}

pub fn lint_skills(o: &SkillLintOpts) -> LintOut {
    let mut out = LintOut::default();
    let (mut total, mut ok, mut scanned) = (0, 0, 0);
    let deny = deny_names(&o.root);
    if deny.is_none() {
        out.errors.push("lint/deny-names.txt is missing or has no word or prefix lines, so the company and person name check cannot run. FIX: restore lint/deny-names.txt".into());
    }
    let mut plugins: Vec<PathBuf> = fs::read_dir(o.root.join("plugins"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    plugins.sort();
    for proot in plugins {
        let sroot = proot.join("skills");
        if !sroot.is_dir() {
            continue;
        }
        let version = fs::read_to_string(proot.join(".claude-plugin/plugin.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["version"].as_str().map(String::from))
            .unwrap_or_default();
        let names: BTreeSet<String> = install::skill_names(&sroot).into_iter().collect();
        for n in &names {
            let errs = lint_skill(&sroot.join(n), &names, &proot, &version);
            total += 1;
            if errs.is_empty() {
                ok += 1;
            }
            if o.verbose {
                let st = if errs.is_empty() {
                    "ok".to_string()
                } else {
                    format!("{} error(s)", errs.len())
                };
                out.found.push(format!("{n:<26} {st}"));
            }
            out.errors
                .extend(errs.into_iter().map(|x| format!("{n}: {x}")));
        }
        for n in required_tags().keys() {
            if !names.contains(*n) {
                out.errors.push(format!("expected skill {n} is missing"));
            }
        }
        scanned += scan_tree(&proot, deny.as_ref(), &mut out.errors);
        check_plugin_files(&proot, &names, &mut out.errors);
        if let Some(m) = &o.mirror {
            mirror(&sroot, m, &mut out.errors);
        }
    }
    scanned += scan_rest(&o.root, deny.as_ref(), &mut out.errors);
    out.errors.extend(readme_code_paths(&o.root));
    let sc = find_shellcheck(o.shellcheck.as_deref());
    check_scripts(&o.root, sc.as_deref(), &mut out.errors, &mut out.notes);
    out.found.insert(
        0,
        format!("skills {total}, passing {ok}; plugin files scanned {scanned}"),
    );
    out
}

pub const LINT_OK: &str = "every skill passes v2 shape, safety and reference checks; lock, harness, guard pin, scripts clean (shellcheck ran); 0 em dashes, 0 secrets, 0 company or person names.";
pub const VALIDATE_OK: &str =
    "manifests parse, every skill has valid frontmatter, no em dashes, no secrets.";

#[cfg(test)]
mod tests {
    use super::*;

    /// Round 41 (B1): a README code block naming a deleted script fails; real files, URLs,
    /// placeholders and paths outside the repo pass.
    #[test]
    fn readme_code_blocks_name_only_files_that_exist() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("plugins/x/scripts")).unwrap();
        std::fs::write(d.path().join("plugins/x/scripts/ok.py"), "").unwrap();
        let fence = "```";
        std::fs::write(
            d.path().join("README.md"),
            format!("run plugins/x/scripts/gone.py outside a block\n{fence}sh\nuv run plugins/x/scripts/ok.py --verify\nuv run plugins/x/scripts/gone.py --verify\ncurl https://example.com/a/b.json <owner>/x.json ~/.claude/s.json /usr/x/y.sh\n{fence}\n"),
        )
        .unwrap();
        let e = readme_code_paths(d.path());
        assert_eq!(
            e,
            vec![
                "README.md:4: a command names plugins/x/scripts/gone.py, which does not exist"
                    .to_string()
            ]
        );
    }

    /// Round 41 (B1): this repo's README names only files that exist.
    #[test]
    fn this_repo_readme_code_blocks_resolve() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(readme_code_paths(&root), Vec::<String>::new());
    }

    /// Built at run time so this file never holds a key-shaped string.
    fn fake_key() -> String {
        format!("SG.{}.{}", "a".repeat(18), "b".repeat(18))
    }

    fn deny_text() -> String {
        format!(
            "# comment\nword 7 {}\nprefix {}\n",
            sha_hex("zorbexo"),
            sha_hex("zork")
        )
    }

    #[test]
    fn deny_names_are_hashed_and_never_printed() {
        let d = DenyNames::parse(&deny_text()).unwrap();
        assert!(
            !deny_text().contains("zorbexo"),
            "the list publishes no name"
        );
        let m = d.find("hello ZorbExo!").unwrap();
        assert!(
            !m.to_lowercase().contains("zorbexo"),
            "the message hides the name: {m}"
        );
        assert!(d.is_match("preZORBEXOpost"), "inside a longer word");
        assert!(!d.is_match("zorbex o and zorb"), "near misses pass");
        assert!(d.is_match("card ZORK-12 is open"));
        assert!(d.is_match("card zork-<n>"));
        assert!(!d.is_match("zork is a game, zork-like, ABC-12"));
        assert!(DenyNames::parse("# nothing\n").is_none());
    }

    /// N10: the REAL list catches a card id with the placeholder prefix and the owner's surname.
    /// The samples are built from parts so this file holds neither name.
    #[test]
    fn the_real_deny_list_catches_the_samples() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let d = deny_names(&root).expect("lint/deny-names.txt");
        let card = format!("{}{}", "DE", "SK-12");
        let surname = ["Chu", "gh"].concat();
        assert!(
            d.is_match(&format!("see {card} for the card")),
            "card prefix"
        );
        assert!(d.is_match(&format!("the Owner {surname}")), "surname");
        assert!(d.is_match(&format!("the owner {}", surname.to_ascii_uppercase())));
        assert!(!d.is_match("see KEY-12 and ABC-3 for the card, the Owner"));
    }

    #[test]
    fn root_docs_examples_and_code_are_scanned_for_names_dashes_and_secrets() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        for (f, body) in [
            ("README.md", "the Zorbexo team\n"),
            ("examples/app/README.md", "owner: zork-12\n"),
            ("crates/x/src/a.rs", "// a \u{2014} dash\n"),
            ("docs.md", fake_key().as_str()),
            ("plugins/p/skip.md", "Zorbexo\n"),
            (
                ".claude-plugin/marketplace.json",
                "{\"owner\":{\"name\":\"Zorbexo\"}}\n",
            ),
        ] {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        let deny = DenyNames::parse(&deny_text());
        let mut errs = Vec::new();
        let n = scan_rest(root, deny.as_ref(), &mut errs);
        let all = errs.join("\n");
        assert!(all.contains("README.md: names"), "{all}");
        assert!(all.contains("examples/app/README.md: names"), "{all}");
        assert!(all.contains("crates/x/src/a.rs: em dash"), "{all}");
        assert!(all.contains("docs.md: likely secret"), "{all}");
        assert!(
            !all.contains("plugins/"),
            "plugins are scanned elsewhere: {all}"
        );
        assert!(
            !all.contains("marketplace.json"),
            "publisher name allowed: {all}"
        );
        assert_eq!(n, 5);
    }

    #[test]
    fn the_plugin_scan_uses_the_one_secret_list() {
        // A shape only the shared list knows (not in the old local list of seven).
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.md"), format!("key {}\n", fake_key())).unwrap();
        let mut errs = Vec::new();
        scan_tree(d.path(), None, &mut errs);
        assert!(errs.iter().any(|e| e.contains("likely secret")), "{errs:?}");
    }

    /// Round 2 (F2): Core names no team key. Any concrete key is flagged, in any case or form;
    /// placeholders, character classes and standards are not.
    #[test]
    fn any_concrete_team_key_is_flagged_in_every_form() {
        let k = "ZED".to_string();
        let lower = k.to_lowercase();
        let capital = format!("{}{}", &k[..1], &lower[1..]);
        let bad = [
            format!("see {k}-12 for the card"),
            format!("branch kojo/{lower}-<id>-slug"),
            format!("branch kojo/{lower}-12"),
            format!("{capital}-<id>"),
            format!("{k}-{{id}}"),
            format!("pattern ^{k}-[0-9]+$"),
            format!("TEAM=\"{k}\""),
            format!("TEAM={k}"),
            format!("{{\"teamKey\": \"{k}\"}}"),
            format!("{{\"team_key\": \"{lower}\"}}"),
            format!("Cards live on Linear team {k}"),
            format!("Cards live on Linear team **{k}**"),
            "kojo/ZZZ-1-anything".to_string(),
            "ship KOJO-<id> today".to_string(),
        ];
        for t in &bad {
            assert!(!hardcoded_team_keys(t).is_empty(), "not flagged: {t}");
        }
        let ok = [
            "<KEY>-<id> and kojo/<KEY>-<id>-slug",
            "kojo/APP-12-fix and APP-12",
            "kojo/ABC-1-x, ^ABC-[0-9]+$, TEAM=\"ABC\"",
            "SHA-256 and UTF-8 and ^[A-Z][A-Z0-9]+-[0-9]+$",
            "HTTP-2, GPT-4, CVE-2024-1234 and PR-8",
            "TEAM=\"$2\" then KEY=\"$K\"",
            "kojo/app-12",
        ];
        for t in ok {
            let got = hardcoded_team_keys(t);
            assert!(got.is_empty(), "wrongly flagged {t}: {got:?}");
        }
        let two = hardcoded_team_keys(&format!("{k}-1 and kojo/{lower}-2 and Q{k}-3"));
        let mut want = vec![k.clone(), format!("Q{k}")];
        want.sort();
        assert_eq!(two, want);
    }

    /// Round 2 (F2): the plugin scan covers .md, .sh and .json, not only .md.
    #[test]
    fn the_plugin_scan_flags_a_hardcoded_key_in_md_sh_and_json() {
        let k = "ZED".to_string();
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.md"), format!("card {k}-12\n")).unwrap();
        fs::write(d.path().join("b.sh"), format!("TEAM=\"{k}\"\n")).unwrap();
        fs::write(
            d.path().join("c.json"),
            format!("{{\"issueKeyPattern\": \"^{k}-[0-9]+$\"}}\n"),
        )
        .unwrap();
        fs::write(d.path().join("d.md"), "card APP-1 and <KEY>-<id>\n").unwrap();
        let mut errs = Vec::new();
        scan_tree(d.path(), None, &mut errs);
        for f in ["a.md", "b.sh", "c.json"] {
            assert!(
                errs.iter()
                    .any(|e| e.starts_with(f) && e.contains("hardcoded team key")),
                "{f}: {errs:?}"
            );
        }
        assert!(!errs.iter().any(|e| e.starts_with("d.md")), "{errs:?}");
    }
}
