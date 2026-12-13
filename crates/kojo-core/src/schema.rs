//! A small JSON Schema 2020-12 validator for the subset `kojo.schema.json` uses, plus
//! Kojo keywords:
//! - `x-kojo-glob`: value must be a well-formed repo-relative glob
//! - `x-kojo-relpath`: value must not climb out of the repo (`..`)
//! - `x-kojo-regex`: value must compile in the linear-time (RE2-style) engine and stay portable
//! - `x-kojo-command`: value must not push, merge, tag, skip hooks or carry secrets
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
    (r"\bgit\s+(-\S+\s+)*(push|tag)\b", "git push or tag"),
    (r"\bgh\s+pr\s+merge\b", "a CLI PR merge"),
    (r"\b(gh|glab)\s+api\b[^|;&]*\bmerge\b", "an API merge"),
    (r"--no-verify\b", "--no-verify"),
    (r"\bgit\s+merge\b", "git merge"),
    (r"--force(-with-lease)?\b", "force flag"),
    (r"\bcurl\b[^|;&]*\|\s*(ba|z)?sh\b", "pipe to shell"),
];

const SECRET_PATTERNS: [(&str, &str); 7] = [
    (r"\bsk-[A-Za-z0-9_-]{16,}", "API key (sk-)"),
    (r"\bwhsec_[A-Za-z0-9]{8,}", "webhook secret (whsec_)"),
    (r"\bgh[pousr]_[A-Za-z0-9]{20,}", "VCS token"),
    (r"\bxox[abprs]-[A-Za-z0-9-]{10,}", "chat token"),
    (r"\bAKIA[0-9A-Z]{16}\b", "cloud access key"),
    (
        r"(postgres(ql)?|mysql|mongodb(\+srv)?|redis)://[^\s/:@]+:[^\s/@]+@",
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

/// Why a gate command is unsafe, if it is.
pub fn command_problem(c: &str) -> Option<String> {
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
                        format!("must be {}, got {}", js(c), js(inst)),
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
                let word = inst.as_str().map(String::from).unwrap_or_else(|| js(inst));
                let hint = closest(&word, names.iter().map(String::as_str))
                    .map(|c| format!(" (closest: \"{c}\")"))
                    .unwrap_or_default();
                let all: Vec<String> = en.iter().map(js).collect();
                errs.push(Diag::error(
                    path,
                    format!("{} is not allowed", js(inst)),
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
                    format!("\"{s}\" does not match the required pattern"),
                    format!("change {path} to match {p}"),
                ));
            }
        }
        let flag = |k: &str| sch.get(k).and_then(Value::as_bool).unwrap_or(false);
        if flag("x-kojo-relpath") && has_dotdot(s) {
            errs.push(Diag::error(
                path,
                format!("\"{s}\" climbs out of the repo (..)"),
                format!("make {path} a path inside the repo, no .. segments"),
            ));
        }
        if flag("x-kojo-glob") {
            if let Some(p) = glob_problem(s) {
                errs.push(Diag::error(
                    path,
                    format!("bad glob \"{s}\": {p}"),
                    format!(
                        "rewrite {path} as a valid repo-relative glob, for example src/**/*.ts"
                    ),
                ));
            }
        }
        if flag("x-kojo-regex") {
            if let Some(p) = regex_problem(s) {
                errs.push(Diag::error(
                    path,
                    format!("bad regex \"{s}\": {p}"),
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
            let sp = format!("{path}.{k}");
            if let Some(p) = pn {
                if !self.rx_match(p, k) {
                    errs.push(Diag::error(
                        &sp,
                        format!("key name \"{k}\" is not allowed"),
                        format!("rename the key to match {p}"),
                    ));
                }
            }
            if let Some(ps) = props.get(k) {
                self.validate(v, ps, &sp, errs);
            } else if ap == Some(&Value::Bool(false)) {
                let mut keys: Vec<&str> = props.keys().map(String::as_str).collect();
                let hint = closest(k, keys.iter().copied())
                    .map(|c| format!(" Did you mean \"{c}\"?"))
                    .unwrap_or_default();
                keys.sort_unstable();
                errs.push(Diag::error(
                    &sp,
                    format!("unknown key \"{k}\".{hint}"),
                    format!(
                        "remove \"{k}\" or fix the spelling. Allowed keys here: {}",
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
    fn invariant_message() {
        let s =
            json!({"type":"object","properties":{"a":{"const":false,"x-kojo-invariant":"never"}}});
        let v = Validator::new(&s);
        let mut errs = Vec::new();
        v.validate(&json!({"a": true}), &s, "$", &mut errs);
        assert!(errs[0].msg.contains("INVARIANT"));
    }
}
