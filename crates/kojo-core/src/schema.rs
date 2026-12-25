//! A small JSON Schema 2020-12 validator for the subset `kojo.schema.json` uses, plus
//! Kojo keywords:
//! - `x-kojo-glob`: value must be a well-formed repo-relative glob
//! - `x-kojo-relpath`: value must not climb out of the repo (`..`)
//! - `x-kojo-regex`: value must compile in the linear-time (RE2-style) engine and stay portable
//! - `x-kojo-command`: value must not push, merge, tag, skip hooks or carry secrets
//! - `x-kojo-model`: value must not name a model Kojo never runs
//! - `x-kojo-invariant`: a const that is a safety invariant (clearer message)
//!
//! Every error is a [`Diag`] with an exact FIX line.

use crate::glob::{glob_problem, has_dotdot};
use crate::report::{closest, Diag};
use regex::Regex;
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The embedded canonical schema (v2.0.0, reads 1.0.0 and 1.1.0 files too).
pub const SCHEMA_JSON: &str = include_str!("../schema/kojo.schema.json");
/// The embedded generic starter config.
pub const STARTER_JSON: &str = include_str!("../schema/starter.kojo.json");

/// The parsed embedded schema.
pub fn schema() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| serde_json::from_str(SCHEMA_JSON).expect("embedded schema parses"))
}

/// The parsed embedded starter config.
pub fn starter() -> Value {
    serde_json::from_str(STARTER_JSON).expect("embedded starter parses")
}

const FORBIDDEN_COMMAND: [(&str, &str); 7] = [
    (
        r"(^|[^A-Za-z0-9_-])git\s+(-\S+\s+)*(push|tag)([^A-Za-z0-9_-]|$)",
        "git push or tag",
    ),
    (
        r"(^|[^A-Za-z0-9_-])gh\s+pr\s+merge([^A-Za-z0-9_-]|$)",
        "a CLI PR merge",
    ),
    (
        r"(^|[^A-Za-z0-9_-])(gh|glab)\s+api([^A-Za-z0-9_-][^|;&]*)?merge",
        "an API merge",
    ),
    (r"--no-verify([^A-Za-z0-9_-]|$)", "--no-verify"),
    (
        r"(^|[^A-Za-z0-9_-])git\s+merge([^A-Za-z0-9_-]|$)",
        "git merge",
    ),
    (r"--force(-with-lease)?([^A-Za-z0-9_-]|$)", "force flag"),
    (
        r"(^|[^A-Za-z0-9_-])curl([^A-Za-z0-9_-][^|;&]*)?\|\s*(ba|z)?sh([^A-Za-z0-9_-]|$)",
        "pipe to shell",
    ),
];

/// Secret shapes. No word-boundary escapes: the left edge is "start or a non-alphanumeric",
/// so a token glued to an underscore or a dash is still caught.
const SECRET_PATTERNS: [(&str, &str); 20] = [
    (
        r#"(?i)(^|[^A-Za-z0-9])(password|passwd)\s*[=:]\s*['"]?[A-Za-z0-9!@#%^&*_+./~-]{4,}"#,
        "password assignment",
    ),
    (
        r#"(?i)(^|[^A-Za-z0-9])api[_-]?key\s*[=:]\s*['"]?[A-Za-z0-9_./+=-]{8,}"#,
        "api_key assignment",
    ),
    (
        r"(^|[^A-Za-z0-9])SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
        "mail API key (SG.)",
    ),
    (
        r"(^|[^A-Za-z0-9])hf_[A-Za-z0-9]{30,}",
        "model hub token (hf_)",
    ),
    (
        r"(^|[^A-Za-z0-9])dop_v1_[A-Za-z0-9]{32,}",
        "cloud host token (dop_v1_)",
    ),
    (r"(^|[^A-Za-z0-9])sk-[A-Za-z0-9_-]{16,}", "API key (sk-)"),
    (
        r"(^|[^A-Za-z0-9])[sr]k_(live|test)_[A-Za-z0-9]{10,}",
        "payment API key",
    ),
    (
        r"(^|[^A-Za-z0-9])whsec_[A-Za-z0-9]{8,}",
        "webhook secret (whsec_)",
    ),
    (r"(^|[^A-Za-z0-9])gh[pousr]_[A-Za-z0-9]{20,}", "VCS token"),
    (
        r"(^|[^A-Za-z0-9])github_pat_[A-Za-z0-9_]{20,}",
        "VCS fine-grained token",
    ),
    (
        r"(^|[^A-Za-z0-9])glpat-[A-Za-z0-9_-]{20,}",
        "VCS token (glpat-)",
    ),
    (
        r"(^|[^A-Za-z0-9])xox[abprs]-[A-Za-z0-9-]{10,}",
        "chat token",
    ),
    (
        r"hooks\.slack\.com/(services|workflows|triggers)/[A-Za-z0-9/_-]{16,}",
        "chat webhook URL",
    ),
    (
        r"(^|[^A-Za-z0-9])(AKIA|ASIA)[0-9A-Z]{16}([^A-Za-z0-9]|$)",
        "cloud access key",
    ),
    (
        r"(^|[^A-Za-z0-9])AIza[0-9A-Za-z_-]{35}",
        "cloud API key (AIza)",
    ),
    (
        r"(^|[^A-Za-z0-9_-])eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
        "JWT",
    ),
    (
        r"(^|[^A-Za-z0-9])[Bb][Ee][Aa][Rr][Ee][Rr]\s+[A-Za-z0-9._~+/=-]{16,}",
        "bearer token",
    ),
    (
        r"(^|[^A-Za-z0-9])npm_[A-Za-z0-9]{30,}",
        "package registry token",
    ),
    (
        r"(postgres(ql)?|mysql|mongodb(\+srv)?|redis|amqps?)://[^\s/:@]+:[^\s/@]+@",
        "URL with password",
    ),
    (r"-----BEGIN [A-Z ]*PRIVATE KEY-----", "private key"),
];

fn compiled(list: &'static [(&'static str, &'static str)]) -> Vec<(Regex, &'static str)> {
    list.iter()
        .map(|(p, l)| (Regex::new(p).expect("static regex"), *l))
        .collect()
}

fn forbidden_rx() -> &'static Vec<(Regex, &'static str)> {
    static R: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    R.get_or_init(|| compiled(&FORBIDDEN_COMMAND))
}

fn secret_rx() -> &'static Vec<(Regex, &'static str)> {
    static R: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    R.get_or_init(|| compiled(&SECRET_PATTERNS))
}

/// Label of the secret a string looks like, if any.
pub fn secret_problem(s: &str) -> Option<&'static str> {
    secret_rx()
        .iter()
        .find(|(r, _)| r.is_match(s))
        .map(|(_, l)| *l)
}

/// A string safe to print in a message: secrets redacted, long values cut.
pub fn shown(s: &str) -> String {
    if let Some(l) = secret_problem(s) {
        return format!("<redacted {l}>");
    }
    let mut out: String = s.chars().take(80).collect();
    if s.chars().count() > 80 {
        out.push_str("...");
    }
    out
}

/// A config key as printed in a message. Anything that is not a short (24 or fewer) plain name, or that holds a secret shape anywhere, is hidden,
/// because a key can carry a value that no pattern recognizes.
/// The secret shapes without their left-edge anchor, for key names (`xsk-...` is still hidden).
fn loose_secret_rx() -> &'static Vec<Regex> {
    static R: OnceLock<Vec<Regex>> = OnceLock::new();
    R.get_or_init(|| {
        SECRET_PATTERNS
            .iter()
            .map(|(p, _)| Regex::new(&p.replace("(^|[^A-Za-z0-9])", "")).expect("static regex"))
            .collect()
    })
}

fn key_label(k: &str) -> String {
    let plain = !k.is_empty()
        && k.chars().count() <= 24
        && !loose_secret_rx().iter().any(|r| r.is_match(k))
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '@' | '/'));
    if plain && secret_problem(k).is_none() {
        k.to_string()
    } else {
        "<redacted key>".to_string()
    }
}

fn shown_v(v: &Value) -> String {
    match v {
        Value::String(s) => format!("\"{}\"", shown(s)),
        other => shown(&js(other)),
    }
}

/// Every string value and object key in `v` that looks like a secret: (path, label).
pub fn secret_scan(v: &Value, path: &str, out: &mut Vec<(String, &'static str)>) {
    match v {
        Value::String(s) => {
            if let Some(l) = secret_problem(s) {
                out.push((path.to_string(), l));
            }
        }
        Value::Array(a) => {
            for (i, it) in a.iter().enumerate() {
                secret_scan(it, &format!("{path}[{i}]"), out);
            }
        }
        Value::Object(o) => {
            for (k, it) in o {
                if let Some(l) = secret_problem(k) {
                    out.push((format!("{path}.<redacted key>"), l));
                    secret_scan(it, &format!("{path}.<redacted key>"), out);
                } else {
                    secret_scan(it, &format!("{path}.{k}"), out);
                }
            }
        }
        _ => {}
    }
}

/// `git commit` arguments that skip the hooks: --no-verify (or an abbreviation) or a -n flag,
/// including inside a short-flag cluster such as -an.
fn skips_hooks(args: &[String]) -> bool {
    for w in args {
        if let Some(long) = w.strip_prefix("--") {
            if long.len() >= 5 && "no-verify".starts_with(long.split('=').next().unwrap_or(long)) {
                return true;
            }
        } else if w.starts_with('-') && w.len() > 1 {
            for ch in w[1..].chars() {
                if ch == 'n' {
                    return true;
                }
                if "mFCctSu".contains(ch) {
                    break; // the rest of the word is this flag's value
                }
            }
        }
    }
    false
}

/// Why one parsed command is unsafe as a gate command, if it is.
fn structured_command_problem(c: &crate::shell::SimpleCmd) -> Option<&'static str> {
    if c.name() == "<too-deep>" || c.name() == "<too-long>" {
        return Some("a command too nested or too long to check");
    }
    if c.argv
        .iter()
        .any(|w| w == "--no-verify" || w.starts_with("--no-verify="))
    {
        return Some("--no-verify");
    }
    if c.argv.iter().any(|w| w.starts_with("--force")) {
        return Some("force flag");
    }
    if c.name() == "git" {
        let g = crate::shell::git_call(&c.argv);
        if g.sub.as_deref() == Some("commit") && skips_hooks(&g.args) {
            return Some("git commit -n (skips hooks)");
        }
        if g.configs
            .iter()
            .any(|k| k.to_ascii_lowercase().starts_with("core.hookspath"))
        {
            return Some("a git hooks override");
        }
        match g.sub.as_deref() {
            Some("push") | Some("tag") => return Some("git push or tag"),
            Some("merge") => return Some("git merge"),
            _ => {}
        }
    }
    if crate::shell::host_write_problem(c).is_some() {
        return Some("a git host API write (or one the guard cannot read)");
    }
    crate::shell::merge_problem(c)
}

/// Why a gate command is unsafe, if it is. The command is split shell-style first (git
/// global options such as -C and -c are skipped, nested commands are followed), then the
/// raw pattern rules run too.
pub fn command_problem(c: &str) -> Option<String> {
    if let Some(l) = crate::shell::parse(c)
        .iter()
        .find_map(structured_command_problem)
    {
        return Some(format!(
            "contains {l} (Kojo never pushes, merges, tags or skips hooks from a gate command)"
        ));
    }
    if let Some((_, l)) = forbidden_rx().iter().find(|(r, _)| r.is_match(c)) {
        return Some(format!(
            "contains {l} (Kojo never pushes, merges, tags or skips hooks from a gate command)"
        ));
    }
    secret_problem(c).map(|l| format!("contains what looks like a secret: {l}"))
}

/// Why a user regex is not portable, if it is not.
pub fn regex_problem(r: &str) -> Option<String> {
    if let Err(e) = Regex::new(r) {
        let first = e
            .to_string()
            .lines()
            .last()
            .unwrap_or("syntax error")
            .trim()
            .to_string();
        return Some(format!("does not compile in the linear-time regex engine ({first}); no lookaround or backreferences"));
    }
    if r.contains("(?P<") || r.contains("(?P=") || r.contains("(?P>") {
        return Some("Python-only named group syntax, use (?<name>...) or no names".into());
    }
    static INLINE: OnceLock<Regex> = OnceLock::new();
    let inline = INLINE.get_or_init(|| Regex::new(r"\(\?[aiLmsux]+\)").expect("static regex"));
    if inline.is_match(r) {
        return Some("inline flags are not portable, remove them".into());
    }
    None
}

/// JSON type name the way the schema spells it.
pub fn tname(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_ok(v: &Value, t: &str) -> bool {
    match t {
        "number" => v.is_number(),
        other => tname(v) == other,
    }
}

fn js(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// Schema validator over one root schema document.
pub struct Validator<'a> {
    root: &'a Value,
    cache: RefCell<HashMap<String, Option<Regex>>>,
}

impl<'a> Validator<'a> {
    pub fn new(root: &'a Value) -> Self {
        Self {
            root,
            cache: RefCell::new(HashMap::new()),
        }
    }

    fn rx_match(&self, pat: &str, s: &str) -> bool {
        let mut c = self.cache.borrow_mut();
        let r = c
            .entry(pat.to_string())
            .or_insert_with(|| Regex::new(pat).ok());
        r.as_ref().map(|r| r.is_match(s)).unwrap_or(false)
    }

    fn resolve(&self, r: &str) -> Option<&'a Value> {
        let mut node = self.root;
        for part in r.strip_prefix("#/")?.split('/') {
            node = node.get(part)?;
        }
        Some(node)
    }

    fn deref(&self, sch: &Value) -> Value {
        if let Some(r) = sch.get("$ref").and_then(Value::as_str) {
            let mut merged: Map<String, Value> = self
                .resolve(r)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Some(o) = sch.as_object() {
                for (k, v) in o {
                    if k != "$ref" {
                        merged.insert(k.clone(), v.clone());
                    }
                }
            }
            return Value::Object(merged);
        }
        sch.clone()
    }

    fn default_hint(sch: &Value) -> String {
        if let Some(d) = sch.get("default") {
            return format!(" (default: {})", js(d));
        }
        if let Some(c) = sch.get("const") {
            return format!(" (value: {})", js(c));
        }
        String::new()
    }

    /// Validate `inst` against `sch`, appending findings to `errs`.
    pub fn validate(&self, inst: &Value, sch: &Value, path: &str, errs: &mut Vec<Diag>) {
        let sch = self.deref(sch);
        if let Some(t) = sch.get("type") {
            let ts: Vec<&str> = match t {
                Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
                Value::String(s) => vec![s.as_str()],
                _ => vec![],
            };
            if !ts.iter().any(|t| type_ok(inst, t)) {
                let want = ts.join(" or ");
                errs.push(Diag::error(
                    path,
                    format!("expected {want}, got {}", tname(inst)),
                    format!(
                        "set {path} to a value of type {want}{}",
                        Self::default_hint(&sch)
                    ),
                ));
                return;
            }
        }
        if let Some(c) = sch.get("const") {
            if inst != c {
                if let Some(inv) = sch.get("x-kojo-invariant").and_then(Value::as_str) {
                    errs.push(Diag::error(
                        path,
                        format!("INVARIANT violated: must be {}. {inv}", js(c)),
                        format!("set {path} to {}", js(c)),
                    ));
                } else {
                    errs.push(Diag::error(
                        path,
                        format!("must be {}, got {}", js(c), shown_v(inst)),
                        format!("set {path} to {}", js(c)),
                    ));
                }
                return;
            }
        }
        if let Some(Value::Array(en)) = sch.get("enum") {
            if !en.contains(inst) {
                let names: Vec<String> = en
                    .iter()
                    .map(|e| e.as_str().map(String::from).unwrap_or_else(|| js(e)))
                    .collect();
                let word = inst.as_str().map(shown).unwrap_or_else(|| shown_v(inst));
                let hint = closest(&word, names.iter().map(String::as_str))
                    .map(|c| format!(" (closest: \"{c}\")"))
                    .unwrap_or_default();
                let all: Vec<String> = en.iter().map(js).collect();
                errs.push(Diag::error(
                    path,
                    format!("{} is not allowed", shown_v(inst)),
                    format!("set {path} to one of {}{hint}", all.join(", ")),
                ));
                return;
            }
        }
        match inst {
            Value::String(s) => self.check_string(s, &sch, path, errs),
            Value::Number(n) => {
                let x = n.as_f64().unwrap_or(0.0);
                if let Some(m) = sch.get("minimum").and_then(Value::as_f64) {
                    if x < m {
                        errs.push(Diag::error(
                            path,
                            format!("{n} is below the minimum {m}"),
                            format!("set {path} to {m} or more"),
                        ));
                    }
                }
                if let Some(m) = sch.get("maximum").and_then(Value::as_f64) {
                    if x > m {
                        errs.push(Diag::error(
                            path,
                            format!("{n} is above the maximum {m}"),
                            format!("set {path} to {m} or less (limits can be tightened, never loosened)"),
                        ));
                    }
                }
            }
            Value::Array(a) => self.check_array(a, &sch, path, errs),
            Value::Object(o) => self.check_object(o, &sch, path, errs),
            _ => {}
        }
        if let Some(cond) = sch.get("if") {
            let mut tmp = Vec::new();
            self.validate(inst, cond, path, &mut tmp);
            let branch = if tmp.is_empty() {
                sch.get("then")
            } else {
                sch.get("else")
            };
            if let Some(b) = branch {
                self.validate(inst, b, path, errs);
            }
        }
        if let Some(Value::Array(all)) = sch.get("allOf") {
            for sub in all {
                self.validate(inst, sub, path, errs);
            }
        }
    }

    fn check_string(&self, s: &str, sch: &Value, path: &str, errs: &mut Vec<Diag>) {
        let n = s.chars().count() as u64;
        if let Some(m) = sch.get("minLength").and_then(Value::as_u64) {
            if n < m {
                errs.push(Diag::error(
                    path,
                    format!("string too short (min {m})"),
                    format!("give {path} at least {m} characters"),
                ));
            }
        }
        if let Some(m) = sch.get("maxLength").and_then(Value::as_u64) {
            if n > m {
                errs.push(Diag::error(
                    path,
                    format!("string too long (max {m})"),
                    format!("shorten {path} to {m} characters or fewer"),
                ));
            }
        }
        if let Some(p) = sch.get("pattern").and_then(Value::as_str) {
            if !self.rx_match(p, s) {
                errs.push(Diag::error(
                    path,
                    format!("\"{}\" does not match the required pattern", shown(s)),
                    format!("change {path} to match {p}"),
                ));
            }
        }
        let flag = |k: &str| sch.get(k).and_then(Value::as_bool).unwrap_or(false);
        if flag("x-kojo-relpath") && has_dotdot(s) {
            errs.push(Diag::error(
                path,
                format!("\"{}\" climbs out of the repo (..)", shown(s)),
                format!("make {path} a path inside the repo, no .. segments"),
            ));
        }
        if flag("x-kojo-glob") {
            if let Some(p) = glob_problem(s) {
                errs.push(Diag::error(
                    path,
                    format!("bad glob \"{}\": {p}", shown(s)),
                    format!(
                        "rewrite {path} as a valid repo-relative glob, for example src/**/*.ts"
                    ),
                ));
            }
        }
        if flag("x-kojo-model") {
            if let Some(why) = crate::station_models::hard_ban_reason(s) {
                errs.push(Diag::error(
                    path,
                    format!("model \"{}\" is banned: {why}", shown(s)),
                    format!("set {path} to an allowed model, for example claude-opus-5-6"),
                ));
            }
        }
        if flag("x-kojo-regex") {
            if let Some(p) = regex_problem(s) {
                errs.push(Diag::error(
                    path,
                    format!("bad regex \"{}\": {p}", shown(s)),
                    format!("rewrite {path} as a portable regex (RE2 syntax)"),
                ));
            }
        }
        if flag("x-kojo-command") {
            if let Some(p) = command_problem(s) {
                errs.push(Diag::error(path, format!("command {p}"), format!("remove it from {path}, or set the command to null if the gate cannot run safely")));
            }
        } else if let Some(l) = secret_problem(s) {
            errs.push(Diag::error(
                path,
                format!("value looks like a secret ({l})"),
                format!("remove it from {path}. Store only env var NAMES, never values"),
            ));
        }
    }

    fn check_array(&self, a: &[Value], sch: &Value, path: &str, errs: &mut Vec<Diag>) {
        let n = a.len() as u64;
        if let Some(m) = sch.get("minItems").and_then(Value::as_u64) {
            if n < m {
                errs.push(Diag::error(
                    path,
                    format!("needs at least {m} item(s), has {n}"),
                    format!("add the missing item(s) to {path}"),
                ));
            }
        }
        if let Some(m) = sch.get("maxItems").and_then(Value::as_u64) {
            if n > m {
                errs.push(Diag::error(
                    path,
                    format!("has {n} items, max is {m}"),
                    format!("remove items from {path} until {m} or fewer remain"),
                ));
            }
        }
        if sch
            .get("uniqueItems")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            for (i, it) in a.iter().enumerate() {
                if a[..i].contains(it) {
                    errs.push(Diag::error(
                        path,
                        format!("duplicate item {}", js(it)),
                        format!("remove the duplicate {} from {path}", js(it)),
                    ));
                    break;
                }
            }
        }
        if let Some(c) = sch.get("contains") {
            let any = a.iter().any(|it| {
                let mut tmp = Vec::new();
                self.validate(it, c, path, &mut tmp);
                tmp.is_empty()
            });
            if !any {
                let fix = sch
                    .get("x-kojo-contains-fix")
                    .and_then(Value::as_str)
                    .map(String::from)
                    .unwrap_or_else(|| format!("add an item matching {}", js(c)));
                let what = c.get("const").cloned().unwrap_or_else(|| c.clone());
                errs.push(Diag::error(
                    path,
                    format!("missing a required entry {}", js(&what)),
                    fix,
                ));
            }
        }
        if let Some(items) = sch.get("items") {
            for (i, it) in a.iter().enumerate() {
                self.validate(it, items, &format!("{path}[{i}]"), errs);
            }
        }
    }

    fn check_object(&self, o: &Map<String, Value>, sch: &Value, path: &str, errs: &mut Vec<Diag>) {
        let empty = Map::new();
        let props = sch
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        if let Some(m) = sch.get("minProperties").and_then(Value::as_u64) {
            if (o.len() as u64) < m {
                let keys: Vec<&str> = props.keys().map(String::as_str).collect();
                errs.push(Diag::error(
                    path,
                    format!("needs at least {m} key(s)"),
                    format!("add at least one of: {}", keys.join(", ")),
                ));
            }
        }
        if let Some(Value::Array(req)) = sch.get("required") {
            for r in req.iter().filter_map(Value::as_str) {
                if !o.contains_key(r) {
                    let hint = props
                        .get(r)
                        .map(|p| Self::default_hint(&self.deref(p)))
                        .unwrap_or_default();
                    errs.push(Diag::error(
                        path,
                        format!("missing required key \"{r}\""),
                        format!("add \"{r}\" to {path}{hint}"),
                    ));
                }
            }
        }
        let ap = sch.get("additionalProperties");
        let pn = sch
            .get("propertyNames")
            .and_then(|p| p.get("pattern"))
            .and_then(Value::as_str);
        for (k, v) in o {
            let key_secret = secret_problem(k);
            let ks = key_label(k);
            let sp = format!("{path}.{ks}");
            if let Some(l) = key_secret {
                errs.push(Diag::error(
                    &sp,
                    format!("key name looks like a secret ({l})"),
                    format!("rename the key under {path}. Store only env var NAMES, never values"),
                ));
            }
            if let Some(p) = pn {
                if !self.rx_match(p, k) {
                    errs.push(Diag::error(
                        &sp,
                        format!("key name \"{ks}\" is not allowed"),
                        format!("rename the key to match {p}"),
                    ));
                }
            }
            if let Some(ps) = props.get(k) {
                self.validate(v, ps, &sp, errs);
            } else if ap == Some(&Value::Bool(false)) {
                let mut keys: Vec<&str> = props.keys().map(String::as_str).collect();
                let hint = if ks == *k {
                    closest(&ks, keys.iter().copied())
                        .map(|c| format!(" Did you mean \"{c}\"?"))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                keys.sort_unstable();
                errs.push(Diag::error(
                    &sp,
                    format!("unknown key \"{ks}\".{hint}"),
                    format!(
                        "remove \"{ks}\" or fix the spelling. Allowed keys here: {}",
                        keys.join(", ")
                    ),
                ));
            } else if let Some(apo @ Value::Object(_)) = ap {
                self.validate(v, apo, &sp, errs);
            }
        }
    }

    /// Copy of `inst` with schema defaults filled in (objects only).
    pub fn effective(&self, inst: &Value, sch: &Value) -> Value {
        let sch = self.deref(sch);
        match inst {
            Value::Object(o) => {
                let mut out = o.clone();
                if let Some(props) = sch.get("properties").and_then(Value::as_object) {
                    for (k, ps) in props {
                        if let Some(v) = o.get(k) {
                            out.insert(k.clone(), self.effective(v, ps));
                        } else if let Some(d) = self.deref(ps).get("default") {
                            out.insert(k.clone(), d.clone());
                        }
                    }
                }
                Value::Object(out)
            }
            Value::Array(a) => match sch.get("items") {
                Some(items) => Value::Array(a.iter().map(|i| self.effective(i, items)).collect()),
                None => inst.clone(),
            },
            _ => inst.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn embedded_schema_patterns_compile() {
        fn walk(v: &Value, bad: &mut Vec<String>) {
            match v {
                Value::Object(o) => {
                    for (k, x) in o {
                        if k == "pattern" {
                            if let Some(p) = x.as_str() {
                                if Regex::new(p).is_err() {
                                    bad.push(p.to_string());
                                }
                            }
                        }
                        walk(x, bad);
                    }
                }
                Value::Array(a) => a.iter().for_each(|x| walk(x, bad)),
                _ => {}
            }
        }
        let mut bad = Vec::new();
        walk(schema(), &mut bad);
        assert!(bad.is_empty(), "patterns that do not compile: {bad:?}");
    }

    #[test]
    fn starter_is_valid() {
        let v = Validator::new(schema());
        let mut errs = Vec::new();
        v.validate(&starter(), schema(), "$", &mut errs);
        assert!(errs.is_empty(), "{errs:?}");
    }

    #[test]
    fn commands_and_secrets() {
        assert!(command_problem("git push origin x").is_some());
        assert!(command_problem("npm test --no-verify").is_some());
        assert!(command_problem("npm test").is_none());
        let fake = format!("token gh{}_{}", "p", "a".repeat(26));
        assert!(secret_problem(&fake).is_some());
        assert!(regex_problem("(?=x)").is_some());
        assert!(regex_problem("(?i)x").is_some());
        assert!(regex_problem("^[A-Z]+-[0-9]+$").is_none());
    }

    #[test]
    fn gate_commands_are_tokenized() {
        for c in [
            "git -C . push origin x",
            "git -c a=b push",
            "git -C sub tag v1",
            "/usr/bin/git merge x",
            "bash -c 'git push'",
            "npm test && $(git push)",
            "gh api -X PUT repos/o/r/pulls/1/merge",
            "curl -X PUT https://h/repos/o/r/pulls/1/merge",
            "gh api graphql -F query=@q.graphql",
            "git commit --no-verify",
            "git -c core.hooksPath=/x commit",
        ] {
            assert!(command_problem(c).is_some(), "{c}");
        }
        for c in [
            "npm test",
            "cargo test --workspace",
            "git diff --stat",
            "npx tsc --noEmit",
        ] {
            assert!(command_problem(c).is_none(), "{c}");
        }
    }

    #[test]
    fn more_secret_shapes_and_edges() {
        let samples = [
            format!("AIza{}", "B".repeat(35)),
            format!("sk_{}_{}", "live", "C".repeat(24)),
            format!("rk_{}_{}", "live", "C".repeat(24)),
            format!("github_{}_{}", "pat", "D".repeat(30)),
            format!("AS{}{}", "IA", "E".repeat(16)),
            format!(
                "eyJ{}.eyJ{}.{}",
                "a".repeat(12),
                "b".repeat(12),
                "c".repeat(12)
            ),
            format!(
                "https://hooks.{}.com/services/{}",
                "slack",
                "T0/B0/".repeat(4)
            ),
            format!("Authorization: Bearer {}", "f".repeat(24)),
            format!("x_gh{}_{}", "p", "a".repeat(26)),
            format!("id-AK{}{}", "IA", "G".repeat(16)),
        ];
        for s in &samples {
            assert!(secret_problem(s).is_some(), "{s}");
            assert!(shown(s).starts_with("<redacted"), "{s}");
        }
        assert!(secret_problem("Bearer ${TOKEN}").is_none());
    }

    #[test]
    fn diag_messages_never_echo_secrets() {
        let fake = format!("gh{}_{}", "p", "a".repeat(26));
        let s = json!({"type":"object","properties":{"g":{"type":"string","x-kojo-glob":true},"e":{"enum":["a"]}},"additionalProperties":false});
        let v = Validator::new(&s);
        let mut errs = Vec::new();
        let mut inst = json!({"g": format!("/{fake}"), "e": fake.clone()});
        inst[fake.as_str()] = json!(1);
        v.validate(&inst, &s, "$", &mut errs);
        assert!(errs.len() >= 3, "{errs:?}");
        for e in &errs {
            assert!(
                !e.msg.contains(&fake) && !e.fix.contains(&fake) && !e.path.contains(&fake),
                "{e:?}"
            );
        }
        let mut hits = Vec::new();
        secret_scan(
            &json!({"notes": [fake.clone()], fake.clone(): "x"}),
            "$",
            &mut hits,
        );
        assert_eq!(hits.len(), 2, "{hits:?}");
    }

    #[test]
    fn invariant_message() {
        let s =
            json!({"type":"object","properties":{"a":{"const":false,"x-kojo-invariant":"never"}}});
        let v = Validator::new(&s);
        let mut errs = Vec::new();
        v.validate(&json!({"a": true}), &s, "$", &mut errs);
        assert!(errs[0].msg.contains("INVARIANT"));
    }

    #[test]
    fn gate_commands_reject_commit_no_verify_in_every_spelling() {
        for c in [
            "git commit -n",
            "git commit -n -m x",
            "git commit -an -m x",
            "git commit -nm x",
            "git commit --no-verify",
            "git commit --no-verif -m x",
            "git -C sub commit -n",
        ] {
            assert!(command_problem(c).is_some(), "{c}");
        }
        for c in [
            "git commit -m 'no -n here'",
            "git commit -m announce",
            "git commit -am fix",
            "git commit --amend --no-edit",
        ] {
            assert!(command_problem(c).is_none(), "{c}");
        }
    }

    #[test]
    fn newer_secret_shapes_are_caught_and_fixtures_are_built_at_runtime() {
        let samples = [
            format!("{}{}{}", "pass", "word", "=hunter2hunter2"),
            format!("{}{}{}", "api", "_key", ": abcd1234efgh5678"),
            format!("{}{}", "API", "-KEY = abcd1234efgh5678"),
            format!("{}{}.{}.{}", "S", "G", "a".repeat(22), "b".repeat(22)),
            format!("{}{}{}", "h", "f_", "c".repeat(34)),
            format!("{}{}{}", "do", "p_v1_", "d".repeat(64)),
        ];
        for s in &samples {
            assert!(secret_problem(s).is_some(), "{} not caught", s.len());
        }
        for ok in [
            "password: <set in env>",
            "api_key: $API_KEY",
            "hf_short",
            "SG.x",
        ] {
            assert!(secret_problem(ok).is_none(), "{ok}");
        }
    }

    #[test]
    fn unknown_key_text_never_prints_a_secret_looking_key() {
        let v = Validator::new(schema());
        let odd = format!("{}{}{}", "pass", "word", "=hunter2hunter2");
        for key in [odd, "x".repeat(60), "has space".to_string()] {
            let inst = serde_json::json!({ key.clone(): 1 });
            let mut errs = Vec::new();
            v.validate(&inst, schema(), "$", &mut errs);
            assert!(!errs.is_empty());
            let text = format!("{errs:?}");
            assert!(!text.contains(&key), "key leaked in: {text}");
        }
        let inst = serde_json::json!({"bogusKey": 1});
        let mut errs = Vec::new();
        v.validate(&inst, schema(), "$", &mut errs);
        assert!(
            format!("{errs:?}").contains("bogusKey"),
            "plain names stay readable"
        );
    }

    #[test]
    fn key_labels_hide_glued_secrets_and_long_names() {
        let glued = format!("x{}-{}", "sk", "A1b2C3d4E5f6G7h8J9k0");
        assert_eq!(key_label(&glued), "<redacted key>");
        assert_eq!(key_label(&"a".repeat(25)), "<redacted key>");
        assert_eq!(key_label(&"a".repeat(24)), "a".repeat(24));
        assert_eq!(key_label("adapters.queue"), "adapters.queue");
    }
}
