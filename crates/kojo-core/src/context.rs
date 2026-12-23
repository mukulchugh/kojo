//! `kojo context compile`: which instruction files apply to a repo, as pointers, never copies.
//!
//! The list comes from the merge-base of the base branch and HEAD, so a branch cannot change the
//! rules that judge it. HEAD only makes the result stricter. Every read is a git object read: no
//! listed file is opened on disk, so a committed link cannot reach outside the repo.
//!
//! Exit codes: 0 pass, 1 missing pointer or dropped required doc, 3 unknown (never a pass).

use crate::adapters::CONTEXT_FILES;
use crate::config::{validate_value, KojoConfig};
use crate::gates::{default_base, merge_base, NO_TRUSTED_BASE};
use crate::git::git;
use crate::glob::GlobSet;
use crate::report::{Diag, Report};
use crate::CONFIG_NAME;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

pub const EXIT_FINDING: i32 = 1;
pub const EXIT_UNKNOWN: i32 = 3;

/// Folders discovery never lists from. An explicit pointer may still name a file in one.
const EXCLUDED: &str = "**/{vendor,node_modules,third_party,fixtures,testdata}/**";

/// The `docs` fields that hold a path (the deprecated way to point at a doc).
const DOCS_FIELDS: [&str; 8] = [
    "agentsGuide",
    "designGuide",
    "decisionsDir",
    "decisionsIndex",
    "platformLimits",
    "qualityFile",
    "proceduresDir",
    "prTemplate",
];

const MAX_LINK_HOPS: usize = 8;
/// The key of the top folder in a [`Tree`].
const TOP: &str = ".";

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Source {
    pub path: String,
    /// Blob SHA of a file (a link's target), or tree SHA of a folder.
    pub sha: String,
    /// `pointer`, `docs` or `discovered`.
    pub origin: &'static str,
    pub scope: String,
    pub required: bool,
}

/// What `kojo context compile` found. `merge_base` and `digest` are None when unknown.
#[derive(Debug, Default)]
pub struct Compiled {
    pub report: Report,
    pub merge_base: Option<String>,
    pub digest: Option<String>,
    pub sources: Vec<Source>,
}

impl Compiled {
    pub fn to_json(&self) -> Value {
        let mut v = self.report.to_json();
        v["mergeBase"] = json!(self.merge_base);
        v["digest"] = json!(self.digest);
        v["sources"] = json!(self.sources);
        v
    }
}

/// Why the list cannot be trusted, and the next step.
struct Unknown(String, String);

/// A failed git read.
impl From<String> for Unknown {
    fn from(why: String) -> Self {
        let fix = "fetch the full history (git fetch --unshallow in a shallow clone), then rerun";
        Self(why, fix.into())
    }
}

#[derive(PartialEq)]
enum Kind {
    File,
    Folder,
    Link,
}

struct Entry {
    kind: Kind,
    sha: String,
}

/// Every path of one commit.
struct Tree<'a> {
    root: &'a Path,
    entries: BTreeMap<String, Entry>,
}

impl<'a> Tree<'a> {
    fn read(root: &'a Path, commit: &str) -> Result<Self, Unknown> {
        let mut entries = BTreeMap::new();
        let sha = git(root, &["rev-parse", &format!("{commit}^{{tree}}")])?;
        let (kind, sha) = (Kind::Folder, sha.trim().to_string());
        entries.insert(TOP.to_string(), Entry { kind, sha });
        let listing = git(root, &["ls-tree", "-r", "-t", "-z", "--full-tree", commit])?;
        for row in listing.split('\0').filter(|r| !r.is_empty()) {
            let (meta, path) = row.split_once('\t').unwrap_or_default();
            let kind = match meta.split(' ').next().unwrap_or_default() {
                "040000" => Kind::Folder,
                "120000" => Kind::Link,
                "160000" => continue, // a submodule: its files are in another repo
                _ => Kind::File,
            };
            let sha = meta.rsplit(' ').next().unwrap_or_default().to_string();
            entries.insert(path.to_string(), Entry { kind, sha });
        }
        Ok(Self { root, entries })
    }

    fn text(&self, e: &Entry) -> Result<String, String> {
        git(self.root, &["cat-file", "blob", &e.sha])
    }

    fn is_folder(&self, path: &str) -> bool {
        matches!(self.entries.get(path), Some(e) if e.kind == Kind::Folder)
    }

    /// The file or folder at `path`. A link is resolved inside this commit only; None when it is
    /// absolute, climbs out, dangles, loops or ends at a folder.
    fn target(&self, path: &str) -> Result<Option<&Entry>, String> {
        let mut at = path.to_string();
        for hop in 0..=MAX_LINK_HOPS {
            let e = self.entries.get(&at);
            match e.map(|e| &e.kind) {
                Some(Kind::Link) => at = self.step(&at, &self.text(&self.entries[&at])?),
                Some(Kind::Folder) if hop > 0 => return Ok(None),
                _ => return Ok(e),
            }
        }
        Ok(None)
    }

    /// The repo path a link names. Empty (no such entry) when it leaves the repo or passes through
    /// something that is not a folder.
    fn step(&self, link: &str, to: &str) -> String {
        let mut at: Vec<&str> = link.split('/').collect();
        at.pop();
        for seg in to.split('/').filter(|s| !s.is_empty() && *s != ".") {
            let lost = !at.is_empty() && !self.is_folder(&at.join("/"));
            if to.starts_with('/') || lost || (seg == ".." && at.pop().is_none()) {
                return String::new();
            }
            if seg != ".." {
                at.push(seg);
            }
        }
        at.join("/")
    }

    /// True when `path` is a file with some text, or a folder that holds one.
    fn has_content(&self, path: &str) -> Result<bool, String> {
        let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
        let prefix = format!("{path}/");
        let below = |p: &str| path == TOP || p.starts_with(&prefix);
        for p in self.entries.keys().filter(|p| *p == path || below(p)) {
            if let Some(e) = self.target(p)?.filter(|e| e.kind == Kind::File) {
                if !self.text(e)?.trim_matches(blank).is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The `kojo.json` of this commit, None when it has none. `label` names the commit.
    fn config(&self, label: &str) -> Result<Option<KojoConfig>, Unknown> {
        let Some(e) = self.entries.get(CONFIG_NAME) else {
            return Ok(None);
        };
        let at = format!("{CONFIG_NAME} at {label}");
        let raw: Value = serde_json::from_str(&self.text(e)?).unwrap_or_default();
        if !raw.is_object() {
            let fix = format!("fix the JSON in {at} (kojo config names the problem), then rerun");
            return Err(Unknown(format!("{at} is not a JSON object"), fix));
        }
        let in_context = |p: &str| p.split(['.', '[']).nth(1) == Some("context");
        if let Some(d) = validate_value(&raw).iter().find(|d| in_context(&d.path)) {
            let why = format!("{at}: {}: {}", d.path, d.msg);
            return Err(Unknown(why, format!("in {at}, {}", d.fix)));
        }
        Ok(Some(KojoConfig::from_value(raw, CONFIG_NAME)))
    }
}

/// Path to (origin, required), once for every path a config points at. A `context` entry wins
/// over a `docs` field.
fn pointers(cfg: Option<&KojoConfig>) -> BTreeMap<String, (&'static str, bool)> {
    let mut out = BTreeMap::new();
    let Some(cfg) = cfg else { return out };
    for field in DOCS_FIELDS {
        if let Some(p) = cfg.str(&format!("docs.{field}")) {
            out.insert(tidy(p), ("docs", false));
        }
    }
    let listed = cfg.get("context.sources").and_then(Value::as_array);
    for s in listed.into_iter().flatten() {
        let path = tidy(s["path"].as_str().unwrap_or_default());
        let required = s["required"] == true || out.get(&path).is_some_and(|(_, r)| *r);
        out.insert(path, ("pointer", required));
    }
    out
}

/// `./docs//a/` -> `docs/a`, so one file is one row however it is written. An absolute path
/// stays as it is and matches nothing.
fn tidy(p: &str) -> String {
    let skip = |s: &&str| !s.is_empty() && *s != ".";
    let segs: Vec<&str> = p.split('/').filter(skip).collect();
    match segs.is_empty() {
        _ if p.starts_with('/') => p.to_string(),
        true => TOP.to_string(),
        false => segs.join("/"),
    }
}

/// Control characters replaced, so a file name can never print a line of its own.
fn printable(p: &str) -> String {
    p.replace(char::is_control, "\u{fffd}")
}

/// Where a discovered file applies: the folder that holds it, or that holds its dot folder.
fn scope_of(path: &str) -> String {
    let folders = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let above = folders.split('/').take_while(|s| !s.starts_with('.'));
    let above: Vec<&str> = above.filter(|s| !s.is_empty()).chain(["**"]).collect();
    printable(&above.join("/"))
}

/// The source list at the merge-base, and what HEAD breaks. Read-only.
pub fn compile(root: &Path, base: Option<&str>) -> Compiled {
    try_compile(root, base).unwrap_or_else(|Unknown(why, fix)| {
        let mut c = Compiled::default();
        let why = format!("CONTEXT unknown: {}", printable(&why));
        c.report.out(why).fix(printable(&fix)).code = EXIT_UNKNOWN;
        c
    })
}

fn try_compile(root: &Path, base: Option<&str>) -> Result<Compiled, Unknown> {
    let no_base = |why| {
        let fix = "pass --base <ref> that shares history with HEAD, for example --base origin/main";
        Unknown(why, fix.into())
    };
    if base.is_some_and(|b| b.starts_with('-')) {
        return Err(no_base("--base is not a ref".into()));
    }
    let base_ref = base
        .map(str::to_string)
        .or_else(|| default_base(root))
        .ok_or_else(|| no_base(NO_TRUSTED_BASE.into()))?;
    let mb = merge_base(root, &base_ref).map_err(no_base)?;
    let short = &mb[..mb.len().min(12)];
    let trusted = Tree::read(root, &mb)?;
    let head = Tree::read(root, "HEAD")?;
    let trusted_cfg = trusted.config(&format!("the merge-base {short}"))?;
    if let (None, Some(c)) = (base, &trusted_cfg) {
        let want = format!("origin/{}", c.base_branch());
        if want != base_ref {
            let why = format!("the base {CONFIG_NAME} names {want}, but this ran on {base_ref}");
            return Err(no_base(why));
        }
    }
    let old = pointers(trusted_cfg.as_ref());
    let new = pointers(head.config("HEAD")?.as_ref());

    let mut findings = Vec::new();
    let mut rows = BTreeMap::new();
    let mut add = |path: &String, t: &Entry, origin, scope, required| {
        let row = Source {
            path: printable(path),
            sha: t.sha.clone(),
            origin,
            scope,
            required,
        };
        rows.insert(path.clone(), row);
    };
    let conventions = GlobSet::new(CONTEXT_FILES.iter().copied());
    let excluded = GlobSet::new([EXCLUDED]);
    for (path, e) in &trusted.entries {
        if e.kind == Kind::Folder || !conventions.is_match(path) || excluded.is_match(path) {
            continue;
        }
        match trusted.target(path)? {
            Some(t) => add(path, t, "discovered", scope_of(path), false),
            None => findings.push(Diag::warn(
                format!("context-link {}", printable(path)),
                "skipped: the link does not end at a file in this repo",
                "point the link at a committed file with a relative path, or remove it",
            )),
        }
    }
    for (path, (origin, required)) in &old {
        if let Some(t) = trusted.target(path)? {
            add(path, t, origin, "**".into(), *required);
        }
    }
    for path in new.keys() {
        if head.target(path)?.is_none() {
            findings.push(Diag::error(
                format!("context-pointers {}", printable(path)),
                format!("{CONFIG_NAME} points here, but HEAD has no such file or folder"),
                format!("commit the file, or correct the path in {CONFIG_NAME} (point at the real file, not at a link to a folder)"),
            ));
        }
    }
    for (path, _) in old.iter().filter(|(_, p)| p.1) {
        let kept = new.get(path).is_some_and(|p| p.1) && head.has_content(path)?;
        if !kept {
            findings.push(Diag::error(
                format!("context-required {}", printable(path)),
                "required at the merge-base, but HEAD deletes it, blanks it or no longer requires it",
                format!("restore it with its text, and keep it in {CONFIG_NAME} context.sources with \"required\": true"),
            ));
        }
    }

    let sources: Vec<Source> = rows.into_values().collect();
    let mut hash = Sha256::new();
    let mut r = Report::new();
    for s in &sources {
        let (path, sha, origin, scope) = (&s.path, &s.sha, s.origin, &s.scope);
        let required = if s.required { "yes" } else { "no" };
        hash.update(format!("{path} {sha}\n"));
        r.out(format!(
            "SOURCE {path} {sha} {origin} scope={scope} required={required}"
        ));
    }
    let digest = format!("sha256:{}", hex::encode(hash.finalize()));
    r.out(format!("DIGEST {digest}"));
    if sources.iter().any(|s| s.origin == "docs") {
        r.out(format!("DEPRECATED docs: list these paths in {CONFIG_NAME} context.sources instead. docs still works for now."));
    }
    for d in &findings {
        r.diag(d);
    }
    let errors = findings.iter().filter(|d| d.is_error()).count();
    let code = if errors > 0 { EXIT_FINDING } else { 0 };
    let word = if errors > 0 { "FAIL" } else { "OK" };
    let count = sources.len();
    r.out(format!(
        "{word}: {errors} error(s), {count} source(s) at {short}"
    ));
    Ok(Compiled {
        report: r.done(code),
        merge_base: Some(mb),
        digest: Some(digest),
        sources,
    })
}
