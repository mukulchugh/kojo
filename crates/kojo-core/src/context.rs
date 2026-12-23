//! `kojo context compile`: which instruction files apply to a repo, as pointers, never copies.
//!
//! The list comes from the merge-base of the base branch and HEAD, so a branch cannot change the
//! rules that judge it. HEAD only makes the result stricter. Every read is a git object read: no
//! listed file is opened on disk, so a committed link cannot reach outside the repo.
//!
//! Copies, links and one-line import stubs of one file are one row. Two warnings, stale and
//! duplicated docs, never change the exit code.
//!
//! Exit codes: 0 pass, 1 missing pointer or dropped required doc, 3 unknown (never a pass).

use crate::adapters::CONTEXT_FILES;
use crate::config::{validate_value, KojoConfig};
use crate::gates::{changed, default_base, merge_base, NO_TRUSTED_BASE};
use crate::git::git;
use crate::glob::GlobSet;
use crate::report::{Diag, Report};
use crate::CONFIG_NAME;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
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
/// Shortest paragraph, in characters, that counts as a duplicate.
const MIN_SHARED: usize = 200;
/// Most duplicate pairs reported: many files that share one paragraph make a quadratic number.
const MAX_DUPE_PAIRS: usize = 100;
/// Largest file read to look for imports or duplicates.
const MAX_SCANNED_BYTES: u64 = 5 * 1024 * 1024;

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
    /// The other listed paths that lead to this same file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// What a config says about one path.
#[derive(Default)]
struct Pointer {
    origin: &'static str,
    required: bool,
    /// Globs of the code this doc describes.
    tracks: Vec<String>,
}

/// The listed paths that lead to one file or folder, before they become one [`Source`].
struct Group {
    path: String,
    sha: String,
    origin: &'static str,
    scopes: BTreeSet<String>,
    required: bool,
    members: Vec<String>,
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

    /// The text of a file, None when it is too large to scan. The size comes from git first, so
    /// a huge file is never loaded.
    fn scannable(&self, e: &Entry) -> Result<Option<String>, String> {
        let size = git(self.root, &["cat-file", "-s", &e.sha])?;
        match size.trim().parse::<u64>() {
            Ok(n) if n <= MAX_SCANNED_BYTES => self.text(e).map(Some),
            _ => Ok(None),
        }
    }

    fn is_folder(&self, path: &str) -> bool {
        matches!(self.entries.get(path), Some(e) if e.kind == Kind::Folder)
    }

    /// The file or folder at `path`, and where it really is. A link is resolved inside this
    /// commit only; None when it is absolute, climbs out, dangles, loops or ends at a folder.
    fn target(&self, path: &str) -> Result<Option<(String, &Entry)>, String> {
        let mut at = path.to_string();
        for hop in 0..=MAX_LINK_HOPS {
            let e = self.entries.get(&at);
            match e.map(|e| &e.kind) {
                Some(Kind::Link) => at = self.step(&at, &self.text(&self.entries[&at])?),
                Some(Kind::Folder) if hop > 0 => return Ok(None),
                _ => return Ok(e.map(|e| (at, e))),
            }
        }
        Ok(None)
    }

    /// Where each import of the stub `e` at `at` ends, None for one that ends at no file here.
    /// Empty when the file is not a stub: every line with text must be `@<path>`. A file too
    /// large to scan is not a stub.
    fn imports(&self, at: &str, e: &Entry) -> Result<Vec<Option<(String, &Entry)>>, String> {
        let text = self.scannable(e)?.unwrap_or_default();
        let lines = text.trim_matches(blank).lines().map(str::trim);
        let path = |l: &str| match l.strip_prefix('@') {
            Some(p) if !p.is_empty() && !p.contains(char::is_whitespace) => Some(self.step(at, p)),
            _ => None,
        };
        let paths: Option<Vec<String>> = lines.filter(|l| !l.is_empty()).map(path).collect();
        let file = |p: String| Ok(self.target(&p)?.filter(|(_, e)| e.kind == Kind::File));
        paths.unwrap_or_default().into_iter().map(file).collect()
    }

    /// Where `path` ends after links and one-line import stubs. The flag is true when only this
    /// path may name it: a folder, or a stub that is not an alias, whose text means something
    /// else in another folder.
    fn original(&self, path: &str) -> Result<Option<(String, &Entry, bool)>, String> {
        let Some(first) = self.target(path)? else {
            return Ok(None);
        };
        let (mut at, mut e) = first.clone();
        for _ in 0..=MAX_LINK_HOPS {
            if e.kind == Kind::Folder {
                return Ok(Some((at, e, true)));
            }
            match self.imports(&at, e)?.as_slice() {
                [] => return Ok(Some((at, e, false))),
                [Some(next)] => (at, e) = next.clone(),
                _ => return Ok(Some((at, e, true))),
            }
        }
        Ok(Some((first.0, first.1, true)))
    }

    /// Every source of this commit by path, one row per file, and the convention links that end
    /// at no file.
    fn sources(
        &self,
        pointers: &BTreeMap<String, Pointer>,
    ) -> Result<(BTreeMap<String, Source>, Vec<String>), String> {
        let conventions = GlobSet::new(CONTEXT_FILES.iter().copied());
        let excluded = GlobSet::new([EXCLUDED]);
        let listed = |(p, e): &(&String, &Entry)| {
            e.kind != Kind::Folder && conventions.is_match(p) && !excluded.is_match(p)
        };
        let mut found = BTreeMap::new();
        for (path, _) in self.entries.iter().filter(listed) {
            found.insert(path, ("discovered", scope_of(path), false));
        }
        for (path, p) in pointers {
            found.insert(path, (p.origin, "**".into(), p.required));
        }
        let mut lost = Vec::new();
        let mut groups: BTreeMap<(bool, String), Group> = BTreeMap::new();
        for (path, (origin, scope, required)) in found {
            let Some((at, e, alone)) = self.original(path)? else {
                let e = self.entries.get_key_value(path);
                lost.extend(e.filter(listed).map(|(p, _)| p.clone()));
                continue;
            };
            let key = if alone { at.clone() } else { e.sha.clone() };
            let g = groups.entry((alone, key)).or_insert_with(|| Group {
                path: at.clone(),
                sha: e.sha.clone(),
                origin,
                scopes: BTreeSet::new(),
                required,
                members: Vec::new(),
            });
            g.path = at.min(std::mem::take(&mut g.path));
            // `pointer` beats `docs` beats `discovered`, which is also their byte order.
            g.origin = origin.max(g.origin);
            g.scopes.insert(scope);
            g.required |= required;
            g.members.push(path.clone());
        }
        let rows = groups.into_values().map(|g| (g.path.clone(), g.into()));
        Ok((rows.collect(), lost))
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
        for p in self.entries.keys().filter(|p| holds(path, p)) {
            if let Some((_, e)) = self.target(p)?.filter(|(_, e)| e.kind == Kind::File) {
                if !self.text(e)?.trim_matches(blank).is_empty() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// True when `path` is an import stub and no import ends at a file.
    fn dangles(&self, path: &str) -> Result<bool, String> {
        let Some((at, e)) = self.target(path)?.filter(|(_, e)| e.kind == Kind::File) else {
            return Ok(false);
        };
        let imports = self.imports(&at, e)?;
        Ok(!imports.is_empty() && imports.iter().all(Option::is_none))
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

impl From<Group> for Source {
    fn from(g: Group) -> Self {
        let all = g.scopes.contains("**");
        let scopes: Vec<String> = g.scopes.into_iter().collect();
        let others = g.members.iter().filter(|m| **m != g.path);
        Self {
            aliases: others.map(|m| printable(m)).collect(),
            path: printable(&g.path),
            sha: g.sha,
            origin: g.origin,
            scope: if all { "**".into() } else { scopes.join(",") },
            required: g.required,
        }
    }
}

fn blank(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// True when `path` is `source`, or is under it when that is a folder.
fn holds(source: &str, path: &str) -> bool {
    let rest = path.strip_prefix(source);
    source == TOP || rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Once for every path a config points at. A `context` entry wins over a `docs` field.
fn pointers(cfg: Option<&KojoConfig>) -> BTreeMap<String, Pointer> {
    let mut out: BTreeMap<String, Pointer> = BTreeMap::new();
    let Some(cfg) = cfg else { return out };
    for field in DOCS_FIELDS {
        if let Some(p) = cfg.str(&format!("docs.{field}")) {
            out.entry(tidy(p)).or_default().origin = "docs";
        }
    }
    let listed = cfg.get("context.sources").and_then(Value::as_array);
    for s in listed.into_iter().flatten() {
        let path = tidy(s["path"].as_str().unwrap_or_default());
        let p = out.entry(path).or_default();
        p.origin = "pointer";
        p.required |= s["required"] == true;
        let globs = s["tracksPaths"].as_array().into_iter().flatten();
        p.tracks
            .extend(globs.filter_map(Value::as_str).map(String::from));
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

/// Docs whose tracked code changed on this branch while the doc did not.
fn stale(
    trusted: &Tree,
    old: &BTreeMap<String, Pointer>,
    changed: &BTreeSet<String>,
) -> Result<Vec<Diag>, String> {
    let mut out = Vec::new();
    for (path, p) in old {
        let globs = GlobSet::new(p.tracks.iter().map(String::as_str));
        let Some(code) = changed.iter().find(|c| globs.is_match(c)) else {
            continue;
        };
        let (Some((link, _)), Some((end, ..))) = (trusted.target(path)?, trusted.original(path)?)
        else {
            continue;
        };
        let touched = |c: &String| holds(path, c) || *c == link || *c == end;
        if !changed.iter().any(touched) {
            out.push(Diag::warn(
                format!("context-stale {}", printable(path)),
                format!("{} changed on this branch, but this doc did not", printable(code)),
                format!("update the doc if the change makes it wrong, or narrow its tracksPaths in {CONFIG_NAME}"),
            ));
        }
    }
    Ok(out)
}

/// Pairs of HEAD files that carry the same long paragraph. Names the files, never the text.
fn duplicates(head: &Tree, new: &BTreeMap<String, Pointer>) -> Result<Vec<Diag>, String> {
    let mut holders: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (path, _) in head.sources(new)?.0 {
        let Some(e) = head.entries.get(&path).filter(|e| e.kind == Kind::File) else {
            continue;
        };
        let Some(text) = head.scannable(e)? else {
            continue;
        };
        let lines: Vec<&str> = text.trim_matches(blank).lines().collect();
        for block in lines.split(|l| l.trim().is_empty()) {
            let words: Vec<&str> = block.iter().flat_map(|l| l.split_whitespace()).collect();
            let paragraph = words.join(" ");
            if paragraph.chars().count() >= MIN_SHARED {
                holders.entry(paragraph).or_default().insert(path.clone());
            }
        }
    }
    let mut pairs = BTreeSet::new();
    'all: for files in holders.values() {
        for a in files {
            for b in files.range(a.clone()..).skip(1) {
                pairs.insert((a, b));
                if pairs.len() >= MAX_DUPE_PAIRS {
                    break 'all;
                }
            }
        }
    }
    let warn = |(a, b): (&String, &String)| {
        let (a, b) = (printable(a), printable(b));
        Diag::warn(
            format!("context-dupes {a}"),
            format!("shares a paragraph of {MIN_SHARED} or more characters with {b}"),
            format!("keep the paragraph in one of {a} and {b}, and point to it from the other"),
        )
    };
    Ok(pairs.into_iter().map(warn).collect())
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

    let (rows, lost) = trusted.sources(&old)?;
    let mut findings = Vec::new();
    for path in &lost {
        findings.push(Diag::warn(
            format!("context-link {}", printable(path)),
            "skipped: the link does not end at a file in this repo",
            "point the link at a committed file with a relative path, or remove it",
        ));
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
    for (path, _) in old.iter().filter(|(_, p)| p.required) {
        let listed = new.get(path).is_some_and(|p| p.required);
        if !listed || !head.has_content(path)? || head.dangles(path)? {
            findings.push(Diag::error(
                format!("context-required {}", printable(path)),
                "required at the merge-base, but HEAD deletes it, blanks it, no longer requires it, or leaves only imports that end at no file",
                format!("restore it with its text, and keep it in {CONFIG_NAME} context.sources with \"required\": true"),
            ));
        }
    }

    let paths = changed(root, &mb)?.into_iter().map(|(p, _)| p).collect();
    findings.extend(stale(&trusted, &old, &paths)?);
    findings.extend(duplicates(&head, &new)?);

    let sources: Vec<Source> = rows.into_values().collect();
    let mut hash = Sha256::new();
    let mut r = Report::new();
    for s in &sources {
        let (path, sha, origin, scope) = (&s.path, &s.sha, s.origin, &s.scope);
        let required = if s.required { "yes" } else { "no" };
        hash.update(format!("{path} {sha}\n"));
        let aliases = match s.aliases.is_empty() {
            true => String::new(),
            false => format!(" aliases={}", s.aliases.join(",")),
        };
        r.out(format!(
            "SOURCE {path} {sha} {origin} scope={scope} required={required}{aliases}"
        ));
    }
    let digest = format!("sha256:{}", hex::encode(hash.finalize()));
    r.out(format!("DIGEST {digest}"));
    let docs = old.iter().filter(|(_, p)| p.origin == "docs");
    let docs: Result<Vec<_>, _> = docs.map(|(path, _)| trusted.target(path)).collect();
    if docs?.iter().any(Option::is_some) {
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
