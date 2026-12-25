//! Deterministic gates. Each returns a [`Report`] with a fixed exit code and FIX lines.
//! Read-only: nothing here merges, pushes, labels or writes to a tracker.
//! Unknown is never a pass: any error inside a gate returns that gate's failing code.
//!
//! | gate | pass | fail |
//! |---|---|---|
//! | branch-name | 0 | 1 |
//! | fresh | 0 | 10 |
//! | slice-size | 0 | 12 |
//! | tier0 | 0 | 13 |
//! | pr-body | 0 | 14 |
//! | scope | 0 | 15 |
//! | cap | 0 | 16 |
//! | tokens | 0 | 19 |
//! | failsig | 0 new | 20 seen |
//! | ratchet | 0 | 21 |
//! | hash | 0 | 1 |
//! | ready | 0 | 1 not ready, 3 unknown |

use crate::adapters;
use crate::baseline::tree_counts;
use crate::config::{cget, KojoConfig, MAX_INITIATIVE_PRS};
use crate::git::{git, git_ok};
use crate::glob::GlobSet;
use crate::protocol::{GateVerdict, PrSnapshot};
use crate::report::Report;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const EXIT_BRANCH: i32 = 1;
pub const EXIT_STALE: i32 = 10;
pub const EXIT_OVER: i32 = 12;
pub const EXIT_TIER: i32 = 13;
pub const EXIT_PR_BODY: i32 = 14;
pub const EXIT_SCOPE: i32 = 15;
pub const EXIT_CAP: i32 = 16;
pub const EXIT_TOKENS: i32 = 19;
pub const EXIT_SEEN: i32 = 20;
pub const EXIT_RATCHET: i32 = 21;
pub const EXIT_PROTECTED: i32 = 22;

/// Diff lines: (path, '+' or '-', text).
pub type Rows = Vec<(String, char, String)>;

const EM_DASH: char = '\u{2014}';

fn rx(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).expect("static regex"))
}

/// Where a gate runs and the repo config it reads.
///
/// `cfg` is the trusted config: `kojo.json` as committed at the merge-base of the base
/// branch and HEAD, read with `git show`. A branch cannot loosen its own gates by editing
/// `kojo.json`, because the working-tree copy is never read for gate rules. When it cannot be
/// read, `cfg` is None and every gate that needs it fails closed.
/// `local` is the working-tree copy, used only for names (branch prefix, team key), never for a
/// pass/fail rule and never for the base branch name.
pub struct Ctx {
    pub root: PathBuf,
    pub cfg: Option<KojoConfig>,
    pub local: Option<KojoConfig>,
    /// The base ref `cfg` was read against.
    pub base_ref: String,
    /// True when no --base was given and origin/staging does not exist.
    no_base: bool,
    cfg_err: Option<String>,
}

/// The base ref used when no --base is given: origin/staging; when the config committed there
/// names another base branch, that branch. Without origin/staging there is no trusted base:
/// the base name is never taken from the working tree, because a branch could name itself.
pub(crate) fn default_base(root: &Path) -> Option<String> {
    let boot = "origin/staging".to_string();
    if !git_ok(root, &["rev-parse", "--verify", "--quiet", &boot]) {
        return None;
    }
    Some(match trusted_config(root, &boot) {
        Ok(c) if c.base_branch() != "staging" => format!("origin/{}", c.base_branch()),
        _ => boot,
    })
}

pub(crate) const NO_TRUSTED_BASE: &str = "no trusted base; pass --base <base>";

/// `kojo.json` at the merge-base of `base` and HEAD. Never the working tree.
pub fn trusted_config(root: &Path, base: &str) -> Result<KojoConfig, String> {
    let mb = merge_base(root, base)?;
    let short = &mb[..mb.len().min(12)];
    let text = git(root, &["show", &format!("{mb}:{}", crate::CONFIG_NAME)]).map_err(|_| {
        format!(
            "no {} committed at the merge-base {short} of {base}",
            crate::CONFIG_NAME
        )
    })?;
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => Ok(KojoConfig::from_value(v, root.join(crate::CONFIG_NAME))),
        _ => Err(format!(
            "{} at the merge-base {short} of {base} is not a JSON object",
            crate::CONFIG_NAME
        )),
    }
}

impl Ctx {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::for_base(root, None)
    }
    /// Context for a gate run against `base` (or the default base).
    pub fn for_base(root: impl Into<PathBuf>, base: Option<&str>) -> Self {
        let root = root.into();
        let local = crate::config::load(&root).ok();
        let (base_ref, no_base) = match base {
            Some(b) => (b.to_string(), false),
            None => match default_base(&root) {
                Some(b) => (b, false),
                None => ("origin/staging".to_string(), true),
            },
        };
        let (mut cfg, mut cfg_err) = if no_base {
            (None, Some(NO_TRUSTED_BASE.to_string()))
        } else {
            match trusted_config(&root, &base_ref) {
                Ok(c) => (Some(c), None),
                Err(e) => (None, Some(e)),
            }
        };
        if base.is_none() {
            if let Some(c) = &cfg {
                let want = format!("origin/{}", c.base_branch());
                if want != base_ref {
                    cfg_err = Some(format!(
                        "the base kojo.json names {want}, but the gates ran against {base_ref}; pass --base"
                    ));
                    cfg = None;
                }
            }
        }
        Self {
            root,
            cfg,
            local,
            base_ref,
            no_base,
            cfg_err,
        }
    }
    /// The base for a gate: --base, else the trusted default. Err when there is none.
    fn require_base(&self, given: Option<&str>) -> Result<String, String> {
        match given {
            Some(b) => Ok(b.to_string()),
            None if self.no_base => Err(NO_TRUSTED_BASE.to_string()),
            None => Ok(self.base_ref.clone()),
        }
    }
    /// Base branch name for the fresh and ready gates: --base, else the trusted config, else
    /// staging. Never the working-tree copy.
    pub fn base_name(&self) -> String {
        self.cfg
            .as_ref()
            .map(|c| c.base_branch())
            .unwrap_or_else(|| "staging".into())
    }
    /// --base wins, else the base the trusted config was read against.
    pub fn base(&self, given: Option<&str>) -> String {
        given
            .map(String::from)
            .unwrap_or_else(|| self.base_ref.clone())
    }
    /// Config for names only (never pass/fail rules): trusted first, then the working tree.
    pub fn names_cfg(&self) -> Option<&KojoConfig> {
        self.cfg.as_ref().or(self.local.as_ref())
    }
    fn cfg_or_report(&self, label: &str, code: i32, why: &str) -> Result<&KojoConfig, Report> {
        match &self.cfg {
            Some(c) => Ok(c),
            None => {
                let mut r = Report::new();
                r.out(format!(
                    "{label} unknown: {}, so {why}. Gate rules come only from the kojo.json committed on the base. Unknown is never a pass.",
                    self.cfg_err.as_deref().unwrap_or("no trusted kojo.json")
                ));
                r.fix("run: kojo init   (writes kojo.json), get it merged to the base branch, then rerun with --base <base>");
                Err(r.done(code))
            }
        }
    }
}

/// Paths no config can unprotect: the repo config itself. A branch that deletes or edits
/// kojo.json, or drops it from protectedPaths or tier0BlockedPaths, is caught anyway.
fn always_protected(p: &str) -> bool {
    p == crate::CONFIG_NAME
}

fn excluded(p: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(^|/)(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|bun\.lockb?|Cargo\.lock|go\.sum|poetry\.lock|uv\.lock|Gemfile\.lock|composer\.lock)$|\.min\.(js|css)$|(^|/)(dist|build|__generated__|generated)/|\.generated\.|\.snap$",
    )
    .is_match(p)
}

pub(crate) fn merge_base(root: &Path, base: &str) -> Result<String, String> {
    git(root, &["merge-base", base, "HEAD"]).map(|s| s.trim().to_string())
}

/// NUL-separated paths from a `git diff -z --name-only` style listing.
fn nul_paths(out: &str) -> Vec<String> {
    out.split('\0')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// (path, changed lines) between merge-base and HEAD. Renames are split into a delete and
/// an add (--no-renames), so a moved file is checked at both its old and its new path.
pub fn changed(root: &Path, base: &str) -> Result<Vec<(String, u64)>, String> {
    let mb = merge_base(root, base)?;
    let out = git(
        root,
        &["diff", "--numstat", "--no-renames", "-z", &mb, "HEAD"],
    )?;
    Ok(out
        .split('\0')
        .filter(|l| !l.is_empty())
        .filter_map(|l| {
            let p: Vec<&str> = l.splitn(3, '\t').collect();
            if p.len() != 3 {
                return None;
            }
            let n = if p[0] == "-" {
                0
            } else {
                p[0].parse::<u64>().unwrap_or(0) + p[1].parse::<u64>().unwrap_or(0)
            };
            Some((p[2].to_string(), n))
        })
        .collect())
}

/// Every path touched between merge-base and the working tree (both sides of a rename),
/// plus untracked files.
pub fn touched(root: &Path, mb: &str) -> Result<BTreeSet<String>, String> {
    let mut files: BTreeSet<String> = nul_paths(&git(
        root,
        &["diff", "--name-only", "--no-renames", "-z", mb],
    )?)
    .into_iter()
    .collect();
    files.extend(untracked(root)?);
    Ok(files)
}

fn counted(rows: &[(String, u64)]) -> u64 {
    rows.iter()
        .filter(|(p, _)| !excluded(p))
        .map(|(_, n)| n)
        .sum()
}

/// (path, '+' or '-', line) between merge-base and the working tree.
pub fn added_removed(root: &Path, base: &str) -> Result<Rows, String> {
    let mb = merge_base(root, base)?;
    let out = git(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "-U0",
            "--no-color",
            "--no-renames",
            "--no-ext-diff",
            &mb,
        ],
    )?;
    let mut cur: Option<String> = None;
    let mut rows = Vec::new();
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("+++ ") {
            if let Some(b) = p.strip_prefix("b/") {
                cur = Some(b.to_string());
            }
        } else if let Some(p) = line.strip_prefix("--- ") {
            if let Some(a) = p.strip_prefix("a/") {
                cur = Some(a.to_string());
            }
        } else if let Some(c) = &cur {
            if let Some(l) = line.strip_prefix('+') {
                rows.push((c.clone(), '+', l.to_string()));
            } else if let Some(l) = line.strip_prefix('-') {
                rows.push((c.clone(), '-', l.to_string()));
            }
        }
    }
    // Untracked files are all added lines: nothing slips past a gate by staying unstaged.
    for f in untracked(root)? {
        if let Ok(bytes) = std::fs::read(root.join(&f)) {
            if !bytes.contains(&0) {
                for l in String::from_utf8_lossy(&bytes).lines() {
                    rows.push((f.clone(), '+', l.to_string()));
                }
            }
        }
    }
    Ok(rows)
}

fn untracked(root: &Path) -> Result<Vec<String>, String> {
    Ok(nul_paths(&git(
        root,
        &["ls-files", "-z", "--others", "--exclude-standard"],
    )?))
}

// ---------- naming and freshness ----------

/// Branch must be <prefix><KEY>-<id>-<slug>, slug lowercase and under 40 chars.
pub fn branch_name(ctx: &Ctx, name: &str, key: Option<&str>) -> Report {
    let mut r = Report::new();
    let prefix = ctx
        .names_cfg()
        .map(|c| c.branch_prefix())
        .unwrap_or_else(|| "kojo/".into());
    let key = key
        .map(String::from)
        .or_else(|| ctx.names_cfg().and_then(|c| c.team_key()));
    let re = Regex::new(&format!(
        r"^{}([A-Z][A-Z0-9]{{1,9}})-([0-9]+)-((?:proto-)?[a-z0-9]+(?:-[a-z0-9]+)*)$",
        regex::escape(&prefix)
    ))
    .expect("branch regex");
    let k = key.clone().unwrap_or_else(|| "<KEY>".into());
    let Some(c) = re.captures(name) else {
        r.out(format!(
            "FAIL  {name} does not match {prefix}<KEY>-<id>-<slug> (lowercase slug, KEY uppercase)"
        ));
        r.fix(format!("git branch -m {prefix}{k}-<id>-<lowercase-slug>"));
        return r.done(EXIT_BRANCH);
    };
    let slug = &c[3];
    if slug.len() > 40 {
        r.out(format!(
            "FAIL  slug is {} chars, keep it under 40",
            slug.len()
        ));
        r.fix(format!(
            "git branch -m {prefix}{}-{}-<shorter-slug>",
            &c[1], &c[2]
        ));
        return r.done(EXIT_BRANCH);
    }
    if let Some(want) = &key {
        if &c[1] != want {
            r.out(format!("FAIL  team key {}, expected {want} (from --key or repo.issueKeyPattern in kojo.json)", &c[1]));
            r.fix(format!(
                "git branch -m {}",
                name.replacen(
                    &format!("{prefix}{}-", &c[1]),
                    &format!("{prefix}{want}-"),
                    1
                )
            ));
            return r.done(EXIT_BRANCH);
        }
    }
    r.out(format!("OK    {name}"));
    r.done(0)
}

/// HEAD must contain the latest base tip.
pub fn fresh(ctx: &Ctx, base: Option<&str>, remote: &str, no_fetch: bool) -> Report {
    let mut r = Report::new();
    let base = base.map(String::from).unwrap_or_else(|| ctx.base_name());
    let res = (|| -> Result<(String, String), String> {
        if !no_fetch {
            git(
                &ctx.root,
                &["fetch", crate::git::UPLOAD_PACK, "--quiet", remote, &base],
            )?;
        }
        let b = git(&ctx.root, &["rev-parse", &format!("{remote}/{base}")])?
            .trim()
            .to_string();
        let h = git(&ctx.root, &["rev-parse", "HEAD"])?.trim().to_string();
        Ok((b, h))
    })();
    let (b, h) = match res {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("STALE unknown: {e}"));
            r.fix(format!(
                "git fetch {remote} {base} && git rev-parse {remote}/{base}"
            ));
            return r.done(EXIT_STALE);
        }
    };
    if git_ok(&ctx.root, &["merge-base", "--is-ancestor", &b, &h]) {
        r.out(format!(
            "OK    HEAD {} contains {remote}/{base} {}",
            &h[..12.min(h.len())],
            &b[..12.min(b.len())]
        ));
        return r.done(0);
    }
    r.out(format!(
        "STALE HEAD {} is missing {remote}/{base} {}. Rebase on it; every gate reruns.",
        &h[..12.min(h.len())],
        &b[..12.min(b.len())]
    ));
    r.fix(format!(
        "git fetch {remote} {base} && git rebase {remote}/{base} && git push --force-with-lease"
    ));
    r.done(EXIT_STALE)
}

// ---------- size and tier ----------

/// Changed lines (lockfiles and generated files excluded) must stay under the cap.
pub fn slice_size(ctx: &Ctx, base: Option<&str>, cap: Option<u64>) -> Report {
    let mut r = Report::new();
    let base = match ctx.require_base(base) {
        Ok(b) => b,
        Err(e) => {
            r.out(format!("OVER  unknown size: {e}"));
            r.fix("run: kojo check slice-size --base <base>   (a trusted base is required)");
            return r.done(EXIT_OVER);
        }
    };
    let cap = cap.unwrap_or_else(|| {
        ctx.cfg
            .as_ref()
            .map(|c| c.max_slice_lines())
            .unwrap_or(crate::config::MAX_SLICE_LINES)
    });
    let rows = match changed(&ctx.root, &base) {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("OVER  unknown size: {e}"));
            r.fix(format!(
                "git fetch origin && kojo check slice-size --base {base}"
            ));
            return r.done(EXIT_OVER);
        }
    };
    let total = counted(&rows);
    let skipped = rows.iter().filter(|(p, _)| excluded(p)).count();
    r.out(format!(
        "lines {total} (cap {cap}; {skipped} generated or lockfile paths excluded)"
    ));
    if total > cap {
        r.out("OVER  ask Spec to split the card before pushing on");
        r.fix(format!("stop pushing; post 'slice is {total} lines, cap {cap}' on the card and route it to Spec for a split"));
        return r.done(EXIT_OVER);
    }
    r.out("OK    under the slice cap");
    r.done(0)
}

fn infra_regex() -> Regex {
    let mut alts = vec![r"(?i)(^|/)Dockerfile|docker-compose|compose\.ya?ml$|\.tf$|\.tfvars$|(^|/)(infra|terraform|k8s|helm|deploy|\.circleci)/".to_string()];
    for p in adapters::all_ci_paths() {
        alts.push(format!("^{}", regex::escape(p)));
    }
    for f in adapters::all_host_config_files() {
        alts.push(format!("(^|/){}$", regex::escape(f)));
    }
    Regex::new(&alts.join("|")).expect("infra regex")
}

/// Tier 0 is decided by code only: every rule must pass.
pub fn tier0(ctx: &Ctx, base: Option<&str>) -> Report {
    let mut r = Report::new();
    let base = match ctx.require_base(base) {
        Ok(b) => b,
        Err(e) => {
            r.out(format!("tier:1  unknown ({e}). Unknown is never tier:0."));
            r.fix("run: kojo check tier0 --base <base>   (a trusted base is required)");
            return r.done(EXIT_TIER);
        }
    };
    let rows = match changed(&ctx.root, &base) {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("tier:1  unknown ({e}). Unknown is never tier:0."));
            r.fix(format!(
                "git fetch origin && kojo check tier0 --base {base}"
            ));
            return r.done(EXIT_TIER);
        }
    };
    let Some(cfg) = &ctx.cfg else {
        r.out(format!(
            "tier:1  unknown: {}. Gate rules come only from the kojo.json committed on the base. Unknown is never tier:0.",
            ctx.cfg_err.as_deref().unwrap_or("no trusted kojo.json")
        ));
        r.fix(format!(
            "commit kojo.json to the base branch, then rerun kojo check tier0 --base {base}"
        ));
        return r.done(EXIT_TIER);
    };
    if rows.is_empty() {
        r.out("tier:1  empty diff. Unknown is never tier:0.");
        r.fix("commit the change first, then rerun kojo check tier0");
        return r.done(EXIT_TIER);
    }
    let cap = cfg.max_slice_lines();
    let paths: Vec<&str> = rows.iter().map(|(p, _)| p.as_str()).collect();
    let rules: Vec<(&str, Regex)> = vec![
        ("no protobuf change", Regex::new(r"\.proto$").expect("re")),
        ("no DB migration", Regex::new(r"(?i)(^|/)(migrations?|migrate)/|\.sql$|(^|/)schema\.prisma$").expect("re")),
        ("no infra or CI config change", infra_regex()),
        (
            "no auth logic change",
            Regex::new(r"(?i)(^|/)(auth|authn|authz|oauth|sso|session|sessions|permissions?|rbac|acl)([/._-]|$)|(^|/)middleware\.[jt]sx?$|jwt").expect("re"),
        ),
        (
            "no audit or monitoring change",
            Regex::new(r"(?i)(^|/)(audit|monitoring|monitor|telemetry|observability|tracing|alerts?)([/._-]|$)|otel|opentelemetry").expect("re"),
        ),
    ];
    let mut misses = 0;
    let mut total_rules = 0;
    let mut line = |r: &mut Report, ok: bool, label: String, detail: String| {
        total_rules += 1;
        if !ok {
            misses += 1;
        }
        r.out(format!(
            "{}  {label} ({detail})",
            if ok { "pass" } else { "MISS" }
        ));
    };
    let n = counted(&rows);
    line(
        &mut r,
        n < cap,
        format!("under {cap} changed lines"),
        format!("{n} lines"),
    );
    for (label, re) in &rules {
        let hits: Vec<&str> = paths.iter().copied().filter(|p| re.is_match(p)).collect();
        line(
            &mut r,
            hits.is_empty(),
            (*label).into(),
            if hits.is_empty() {
                "none".into()
            } else {
                hits[..hits.len().min(5)].join(", ")
            },
        );
    }
    {
        let hits: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|p| always_protected(p))
            .collect();
        line(
            &mut r,
            hits.is_empty(),
            "no kojo.json change (always blocked)".into(),
            if hits.is_empty() {
                "none".into()
            } else {
                hits.join(", ")
            },
        );
        let blocked = cfg.strings("boundaries.tier0BlockedPaths");
        let bset = GlobSet::new(blocked.iter().map(String::as_str));
        let hits: Vec<&str> = paths.iter().copied().filter(|p| bset.is_match(p)).collect();
        line(
            &mut r,
            hits.is_empty(),
            "no boundaries.tier0BlockedPaths match".into(),
            if hits.is_empty() {
                "none".into()
            } else {
                hits[..hits.len().min(5)].join(", ")
            },
        );
        let eligible = cfg.strings("boundaries.tier0EligiblePaths");
        if !eligible.is_empty() {
            let eset = GlobSet::new(eligible.iter().map(String::as_str));
            let out: Vec<&str> = paths
                .iter()
                .copied()
                .filter(|p| !eset.is_match(p))
                .collect();
            line(
                &mut r,
                out.is_empty(),
                "every file in boundaries.tier0EligiblePaths".into(),
                if out.is_empty() {
                    "all".into()
                } else {
                    out[..out.len().min(5)].join(", ")
                },
            );
        }
    }
    if misses > 0 {
        r.out(format!(
            "tier:1  {misses} of {total_rules} failed. Owner review required."
        ));
        r.fix("label the PR tier:1 (never tier:0) and list the MISS lines in the merge packet");
        return r.done(EXIT_TIER);
    }
    r.out(format!("tier:0  all {total_rules} confirmed by code"));
    r.done(0)
}

// ---------- hashes ----------

fn norm(text: &str) -> String {
    let t = text.replace("\r\n", "\n");
    let joined: Vec<&str> = t.split('\n').map(str::trim_end).collect();
    format!("{}\n", joined.join("\n").trim())
}

/// Normalized body under the `**Spec hash:**` line.
pub fn spec_hash_input(text: &str) -> Result<String, String> {
    let t = text.replace("\r\n", "\n");
    let lines: Vec<&str> = t.split('\n').collect();
    let i = lines
        .iter()
        .position(|l| l.starts_with("**Spec hash:**"))
        .ok_or("no **Spec hash:** line")?;
    Ok(norm(&lines[i + 1..].join("\n")))
}

/// Normalized criteria block between the contract markers.
pub fn contract_hash_input(text: &str) -> Result<String, String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let t = text.replace("\r\n", "\n");
    rx(
        &R,
        r"(?s)<!-- contract:begin -->\n(.*?)<!-- contract:end -->",
    )
    .captures(&t)
    .map(|c| norm(&c[1]))
    .ok_or_else(|| "no <!-- contract:begin --> ... <!-- contract:end --> block".to_string())
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// `hash spec|contract FILE`: prints sha256:<hex>.
pub fn hash(kind: &str, file: &Path) -> Report {
    let mut r = Report::new();
    let res = std::fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|t| {
            if kind == "spec" {
                spec_hash_input(&t)
            } else {
                contract_hash_input(&t)
            }
        });
    match res {
        Ok(body) => {
            r.out(format!("sha256:{}", sha256_hex(body.as_bytes())));
            r.done(0)
        }
        Err(e) => {
            r.out(format!("FAIL  {e}"));
            r.fix(if kind == "spec" {
                "add a **Spec hash:** line above the body"
            } else {
                "wrap the criteria table in <!-- contract:begin --> and <!-- contract:end --> lines"
            });
            r.done(1)
        }
    }
}

// ---------- failure signature dedup ----------

pub struct FailsigArgs<'a> {
    pub card: &'a str,
    pub sha: &'a str,
    pub check: &'a str,
    pub status: &'a str,
    pub log: Option<&'a Path>,
    pub state: Option<&'a Path>,
    pub record: bool,
}

/// Same failure on the same SHA is sent once.
pub fn failsig(a: &FailsigArgs) -> Report {
    static TS: OnceLock<Regex> = OnceLock::new();
    let mut r = Report::new();
    let mut tail = String::new();
    if let Some(log) = a.log {
        let text = match std::fs::read(log) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                r.out(format!("FAIL  {e}"));
                r.fix("save the CI log to a file and pass --log <file>");
                return r.done(1);
            }
        };
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let re = rx(&TS, r"\d{4}-\d\d-\d\dT[\d:.]+Z?|\b\d+(\.\d+)?m?s\b");
        tail = lines[lines.len().saturating_sub(20)..]
            .iter()
            .map(|l| re.replace_all(l, "").into_owned())
            .collect::<Vec<_>>()
            .join("\n");
    }
    let sig = &sha256_hex([a.check, a.sha, a.status, &tail].join("\u{1f}").as_bytes())[..16];
    let key = format!("{}:{}:{sig}", a.card, a.sha);
    let seen: BTreeSet<String> = a
        .state
        .and_then(|s| std::fs::read_to_string(s).ok())
        .map(|t| t.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    if seen.contains(&key) {
        r.out(format!(
            "SEEN  {key} (same failure already sent; do not wake Maker)"
        ));
        r.fix(
            "do nothing until a new commit or a changed log tail; the 3 [ci-fix] cap still counts",
        );
        return r.done(EXIT_SEEN);
    }
    if a.record {
        let Some(state) = a.state else {
            r.out("FAIL  --record needs --state");
            r.fix("rerun with --state $HOME/.kojo/failsig.state --record");
            return r.done(1);
        };
        if let Err(e) = append_line(state, &key) {
            r.out(format!("FAIL  {e}"));
            r.fix("make the --state file writable");
            return r.done(1);
        }
        r.out(format!("SAVED {key}"));
        return r.done(0);
    }
    r.out(format!("NEW   {key} (send it, then rerun with --record)"));
    r.done(0)
}

fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(f, "{line}")
}

// ---------- readiness from a normalized PR snapshot ----------

pub struct ReadyArgs<'a> {
    pub sha: &'a str,
    pub base: &'a str,
    pub stop_label: &'a str,
    /// Optional cross-checks: when given, each must equal the head SHA. They never stand in
    /// for a structured verdict.
    pub critic_sha: Option<&'a str>,
    pub witness_sha: Option<&'a str>,
    pub sentinel_sha: Option<&'a str>,
    /// Additive only: true forces a Sentinel verdict. A `flag:*` label on the PR does too,
    /// and false never removes that requirement.
    pub flagged: bool,
    /// Structured gate verdicts. Critic, Witness (and Sentinel when flagged) each need a
    /// PASS verdict on the head SHA.
    pub verdicts: &'a [GateVerdict],
    /// Vendor separation as kojo.json declares it (review.vendorSeparation).
    pub vendor: VendorRule,
}

/// Vendor separation from kojo.json. Required by default; a waiver needs a reason and is
/// recorded by every gate that reads verdicts, never applied silently.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum VendorRule {
    #[default]
    Required,
    Waived {
        reason: String,
    },
}

impl VendorRule {
    pub fn from_config(cfg: Option<&serde_json::Value>) -> Self {
        let Some(c) = cfg else {
            return VendorRule::Required;
        };
        match c
            .pointer("/review/vendorSeparation")
            .and_then(|v| v.as_str())
        {
            Some("waived") => VendorRule::Waived {
                reason: c
                    .pointer("/review/reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            },
            _ => VendorRule::Required,
        }
    }
}

const REVIEWERS: [&str; 2] = ["critic", "sentinel"];

/// Vendor separation problems, plus the waiver line to record when it is waived.
fn vendor_check(
    rule: &VendorRule,
    verdicts: &[GateVerdict],
    sha: &str,
) -> (Vec<(String, String)>, Option<String>) {
    let maker = verdicts
        .iter()
        .find(|v| v.actor.station.eq_ignore_ascii_case("maker"));
    let reviewers: Vec<&GateVerdict> = verdicts
        .iter()
        .filter(|v| {
            v.sha == sha
                && REVIEWERS
                    .iter()
                    .any(|r| v.actor.station.eq_ignore_ascii_case(r))
        })
        .collect();
    let mut why = Vec::new();
    match rule {
        VendorRule::Required => {
            let fam = maker
                .and_then(|m| m.actor.model_family.as_deref())
                .map(str::to_ascii_lowercase);
            if fam.is_none() && !reviewers.is_empty() {
                // Separation cannot be shown without the writer's family: fail, never pass quietly.
                why.push((
                    "the Maker's model family is not recorded, so vendor separation cannot be checked".into(),
                    "the Maker verdict must carry actor.modelFamily, or the owner declares review.vendorSeparation \"waived\" with a reason in kojo.json".into(),
                ));
            }
            if let Some(fam) = fam {
                for v in &reviewers {
                    if v.actor
                        .model_family
                        .as_deref()
                        .map(str::to_ascii_lowercase)
                        .as_deref()
                        == Some(fam.as_str())
                    {
                        why.push((
                            format!("{} shares the Maker's model family {fam} (vendor separation is required)", v.actor.station),
                            "rerun that review on a different model vendor, or the owner declares review.vendorSeparation \"waived\" with a reason in kojo.json".into(),
                        ));
                    }
                }
            }
            (why, None)
        }
        VendorRule::Waived { reason } => {
            if reason.chars().count() < 10 {
                why.push((
                    "vendor separation is waived without a reason".into(),
                    "the owner adds review.reason (why one vendor) to kojo.json, or removes the waiver".into(),
                ));
            }
            if let Some(m) = maker {
                for v in &reviewers {
                    if v.actor.session == m.actor.session {
                        why.push((
                            format!("{} ran in the Maker's session; the waiver's fallback needs a fresh context", v.actor.station),
                            "rerun the review in a fresh context with the reviewer prompt, not the writer's".into(),
                        ));
                    }
                }
            }
            let line = format!(
                "WAIVED vendor separation (kojo.json review.vendorSeparation): {}. Fallback: fresh-context review with a different prompt; {} reviewer verdict(s) on this SHA.",
                if reason.is_empty() { "no reason given" } else { reason.as_str() },
                reviewers.len()
            );
            (why, Some(line))
        }
    }
}

/// The session behind the PASS for `station` on `sha`, when the verdicts allow it. Every verdict
/// for that gate on that SHA must PASS, name the same station as its actor, and come from one
/// session. One FAIL, or a verdict whose gate and actor.station disagree, blocks.
fn pass_session(verdicts: &[GateVerdict], station: &str, sha: &str) -> Result<String, String> {
    let mine: Vec<&GateVerdict> = verdicts
        .iter()
        .filter(|v| {
            v.sha == sha
                && (v.gate.eq_ignore_ascii_case(station)
                    || v.actor.station.eq_ignore_ascii_case(station))
        })
        .collect();
    if mine.is_empty() {
        return Err("no structured PASS verdict".into());
    }
    if mine.iter().any(|v| {
        !v.gate.eq_ignore_ascii_case(station) || !v.actor.station.eq_ignore_ascii_case(station)
    }) {
        return Err("a verdict's gate and actor.station disagree".into());
    }
    if !mine.iter().all(|v| v.passes_on(sha)) {
        return Err("a verdict on this SHA is not PASS".into());
    }
    let s = &mine[0].actor.session;
    if s.trim().is_empty() || mine.iter().any(|v| &v.actor.session != s) {
        return Err("its verdicts do not come from one named session".into());
    }
    Ok(s.clone())
}

/// Ready for the owner: head, base, fresh, green, no threads, no conflict, no stop flag,
/// and every gate verdict on this exact SHA. Reads a [`PrSnapshot`] from the vcs adapter.
pub fn ready(snapshot: Result<PrSnapshot, String>, a: &ReadyArgs) -> Report {
    let mut r = Report::new();
    let pr = match snapshot {
        Ok(p) => p,
        Err(e) => {
            r.out(format!("UNKNOWN {e}. Unknown counts as not ready."));
            r.fix("rerun with --pr N once gh can read the PR, or pass a fresh PR snapshot (JSON) from the vcs adapter with --snapshot");
            return r.done(3);
        }
    };
    let (Some(threads), Some(labels)) = (pr.unresolved_threads, pr.labels.clone()) else {
        r.out(
            "UNKNOWN snapshot is missing unresolvedThreads or labels. Unknown counts as not ready.",
        );
        r.fix("make the vcs adapter report unresolvedThreads (a number) and labels (a list), then rerun ready");
        return r.done(3);
    };
    let short = |s: &str| s.chars().take(12).collect::<String>();
    let mut why: Vec<(String, String)> = Vec::new();
    if pr.state != "open" {
        why.push((
            format!("PR is {}", pr.state),
            "reopen or pick the open PR for this card".into(),
        ));
    }
    if pr.head_sha != a.sha {
        why.push((
            format!(
                "SHA {} is not the head ({})",
                short(a.sha),
                short(&pr.head_sha)
            ),
            "rerun every gate on the current head SHA".into(),
        ));
    }
    if pr.base_branch != a.base {
        why.push((
            format!("base is {}, not {}", pr.base_branch, a.base),
            format!("retarget the PR to {}", a.base),
        ));
    }
    if pr.behind_by != Some(0) {
        let n = pr
            .behind_by
            .map(|n| n.to_string())
            .unwrap_or_else(|| "unknown".into());
        why.push((
            format!("branch is {n} commits behind {}", a.base),
            format!(
                "git fetch origin {0} && git rebase origin/{0} && git push --force-with-lease",
                a.base
            ),
        ));
    }
    if pr.mergeable != "clean" {
        why.push((
            format!("mergeable is {}", pr.mergeable),
            format!(
                "rebase on origin/{} and resolve conflicts by intent",
                a.base
            ),
        ));
    }
    let mut checks: BTreeMap<&str, &str> = BTreeMap::new();
    for c in &pr.checks {
        checks.insert(&c.name, &c.state);
    }
    if checks.is_empty() {
        why.push((
            "no checks reported".into(),
            "wait for CI; no checks after 120s is a failure".into(),
        ));
    }
    for (n, s) in &checks {
        if *s != "pass" {
            why.push((
                format!("check {n} is {s}"),
                format!("fix the failing check {n} (3 [ci-fix] cap)"),
            ));
        }
    }
    if threads > 0 {
        why.push((
            format!("{threads} unresolved review threads"),
            "resolve or answer each review thread, then rerun ready".into(),
        ));
    }
    if labels.iter().any(|l| l.eq_ignore_ascii_case(a.stop_label)) {
        why.push((
            format!("stop flag {} is set", a.stop_label),
            "wait: only the owner clears the stop flag".into(),
        ));
    }
    let flagged = a.flagged
        || labels
            .iter()
            .any(|l| l.to_ascii_lowercase().starts_with("flag:"));
    // The Maker's own verdict names the session it wrote in. No review or proof may come from it.
    let maker_session = a
        .verdicts
        .iter()
        .find(|v| v.actor.station.eq_ignore_ascii_case("maker"))
        .map(|v| v.actor.session.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut sessions: Vec<(&str, String)> = Vec::new();
    for (gate, station, val, required, fix) in [
        (
            "Critic proceed",
            "critic",
            a.critic_sha,
            true,
            "run the Critic review (fresh context) on the head SHA and record its PASS verdict",
        ),
        (
            "Witness PASS",
            "witness",
            a.witness_sha,
            true,
            "run Witness blind proof on the head SHA and record its PASS verdict",
        ),
        (
            "Sentinel clear",
            "sentinel",
            a.sentinel_sha,
            flagged,
            "run the Sentinel security pass on the head SHA and record its PASS verdict",
        ),
    ] {
        if !required {
            continue;
        }
        if let Some(v) = val.filter(|v| *v != a.sha) {
            why.push((
                format!("{gate} is on {}, not the head", short(v)),
                fix.into(),
            ));
        } else {
            match pass_session(a.verdicts, station, a.sha) {
                Ok(s) => {
                    if maker_session.as_deref() == Some(s.trim()) {
                        why.push((
                            format!("{gate} ran in the Maker's session; review and proof need a fresh context"),
                            fix.into(),
                        ));
                    }
                    if let Some((other, _)) = sessions.iter().find(|(_, x)| *x == s) {
                        why.push((
                            format!("{gate} and {other} share one session; each gate needs its own fresh context"),
                            fix.into(),
                        ));
                    }
                    sessions.push((gate, s));
                }
                Err(e) => why.push((
                    format!("{gate}: {e} on the head {}", short(a.sha)),
                    fix.into(),
                )),
            }
        }
    }
    if maker_session.is_none() && !sessions.is_empty() {
        why.push((
            "no Maker verdict with a session, so the gate cannot check that reviews ran outside the writer's context".into(),
            "the Maker records its verdict with actor.station \"maker\", its session and modelFamily".into(),
        ));
    }
    let (vwhy, waiver) = vendor_check(&a.vendor, a.verdicts, a.sha);
    why.extend(vwhy);
    if let Some(w) = waiver {
        r.out(w);
    }
    if why.is_empty() {
        r.out(format!("READY {} on {}: head, base, fresh, green, no threads, no conflict, no stop flag, PASS verdicts on SHA", short(a.sha), a.base));
        return r.done(0);
    }
    r.out("NOT READY");
    for (w, _) in &why {
        r.out(format!("  - {w}"));
    }
    for (_, f) in &why {
        r.fix(f);
    }
    r.done(1)
}

// ---------- PR body ----------

/// PR body must carry the parts the owner reads.
pub fn pr_body(file: &Path, docs: bool, max_lines: usize) -> Report {
    static FOOT: OnceLock<Regex> = OnceLock::new();
    static DEC: OnceLock<Regex> = OnceLock::new();
    static BA: OnceLock<Regex> = OnceLock::new();
    let mut r = Report::new();
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => {
            r.out(format!("FAIL  {e}"));
            r.fix("write the PR body to a file and pass its path");
            return r.done(EXIT_PR_BODY);
        }
    };
    let mut miss: Vec<(String, &str)> = Vec::new();
    if text.contains(EM_DASH) {
        miss.push((
            "contains an em dash".into(),
            "replace each em dash with a comma, colon or period",
        ));
    }
    if !rx(&FOOT, r"Written by Kojo \([A-Za-z]+\)").is_match(&text) {
        miss.push((
            "footer \"Written by Kojo (<station>)\"".into(),
            "append the line: Written by Kojo (<Station>)",
        ));
    }
    if docs {
        for (need, fix) in [
            (
                "Decisions logged",
                "add a 'Decisions logged' section with the | Decision | Choice | Why | table",
            ),
            (
                "Guide changes",
                "add a 'Guide changes' section ('None: checked <paths>' if none)",
            ),
        ] {
            if !text.contains(need) {
                miss.push((format!("section {need}"), fix));
            }
        }
        if !rx(&DEC, r"\|\s*Decision\s*\|\s*Choice\s*\|\s*Why\s*\|").is_match(&text) {
            miss.push(("Decisions logged table header | Decision | Choice | Why |".into(), "add the header row | Decision | Choice | Why | Alternatives rejected | Where logged | Source |"));
        }
    } else {
        let n = text.trim().lines().count();
        if n > max_lines {
            miss.push((
                format!("{n} lines, max {max_lines}"),
                "cut the PR body to the essentials; detail goes in the card",
            ));
        }
        if !rx(
            &BA,
            r"\|\s*Criterion\s*\|\s*Before\s*\|\s*After\s*\|\s*Proof\s*\|",
        )
        .is_match(&text)
        {
            miss.push((
                "Before/After table | Criterion | Before | After | Proof |".into(),
                "add the | Criterion | Before | After | Proof | table, one row per Cn",
            ));
        }
        if !text.contains("```") {
            miss.push((
                "pasted proving output (a fenced block)".into(),
                "paste each proving command's real output in a fenced block",
            ));
        }
    }
    if miss.is_empty() {
        r.out("OK    PR body has every required part");
        return r.done(0);
    }
    r.out("FAIL");
    for (m, _) in &miss {
        r.out(format!("  - missing or wrong: {m}"));
    }
    for (_, f) in &miss {
        r.fix(f);
    }
    r.done(EXIT_PR_BODY)
}

// ---------- ratchet ----------

fn test_file(p: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(\.test\.|\.spec\.|_test\.(py|go|rs)$|(^|/)test_[^/]+\.py$|(^|/)(tests?|__tests__)/)",
    )
    .is_match(p)
}

fn ratchet_hits(line: &str, off: &BTreeSet<&str>) -> Vec<&'static str> {
    static SKIP: OnceLock<Regex> = OnceLock::new();
    static IGN: OnceLock<Regex> = OnceLock::new();
    static TICKET: OnceLock<Regex> = OnceLock::new();
    static LINT: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    let skip = rx(
        &SKIP,
        r"\b(it|test|describe|context)\.(skip|todo)\s*\(|\bx(it|describe|test)\s*\(|@pytest\.mark\.skip|\bt\.Skip\(|\.only\s*\(|#\[ignore\]",
    );
    if !off.contains("skip") && skip.is_match(line) {
        out.push("skip");
    }
    if !off.contains("suppress") {
        if rx(&IGN, r"@ts-ignore|@ts-nocheck").is_match(line) {
            out.push("ts-ignore");
        }
        if let Some(i) = line.find("@ts-expect-error") {
            if !rx(&TICKET, r"[A-Z][A-Z0-9]+-\d+|https?://").is_match(&line[i..]) {
                out.push("ts-expect-error-no-ticket");
            }
        }
        if rx(&LINT, r"eslint-disable|biome-ignore|oxlint-disable|# *noqa|# *type: *ignore|# *pylint: *disable|//nolint|#\[allow\(").is_match(line) {
            out.push("lint-disable");
        }
    }
    out
}

/// No new skips, suppressions, deleted tests, loosened thresholds, or counts above baseline.
pub fn ratchet(ctx: &Ctx, base: Option<&str>) -> Report {
    static CASE: OnceLock<Regex> = OnceLock::new();
    static THRESH: OnceLock<Regex> = OnceLock::new();
    static LOOSEN_UP: OnceLock<Regex> = OnceLock::new();
    let cfg = match ctx.cfg_or_report("WORSE", EXIT_RATCHET, "no ratchet settings or baseline") {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut r = Report::new();
    let base = ctx.base(base);
    let res = (|| -> Result<(Rows, Vec<String>), String> {
        let rows = added_removed(&ctx.root, &base)?;
        let mb = merge_base(&ctx.root, &base)?;
        let del = git(
            &ctx.root,
            &[
                "diff",
                "--name-only",
                "--no-renames",
                "-z",
                "--diff-filter=D",
                &mb,
            ],
        )?;
        Ok((rows, nul_paths(&del)))
    })();
    let (rows, deleted) = match res {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("WORSE unknown: {e}"));
            r.fix(format!(
                "git fetch origin && kojo check ratchet --base {base}"
            ));
            return r.done(EXIT_RATCHET);
        }
    };
    let mut off = BTreeSet::new();
    if cfg.get("ratchet.blockNewSkips") == Some(&Value::Bool(false)) {
        off.insert("skip");
    }
    if cfg.get("ratchet.blockNewSuppressions") == Some(&Value::Bool(false)) {
        off.insert("suppress");
    }
    let mut bad: Vec<(String, String, String)> = Vec::new();
    for (path, sign, line) in &rows {
        if *sign != '+' || path.ends_with(".md") {
            continue;
        }
        for k in ratchet_hits(line, &off) {
            bad.push((
                k.into(),
                path.clone(),
                line.trim().chars().take(100).collect(),
            ));
        }
    }
    if cfg.get("ratchet.blockDeletedTests") != Some(&Value::Bool(false)) {
        for p in deleted.iter().filter(|p| test_file(p)) {
            bad.push(("deleted-test-file".into(), p.clone(), String::new()));
        }
        let case = rx(
            &CASE,
            r"^\s*(it|test)\s*\(|^\s*def test_|^\s*#\[test\]|^\s*func Test",
        );
        let mut per: BTreeMap<&str, i64> = BTreeMap::new();
        for (path, sign, line) in &rows {
            if test_file(path) && case.is_match(line) {
                *per.entry(path).or_default() += if *sign == '+' { 1 } else { -1 };
            }
        }
        for (p, net) in per {
            if net < 0 && !deleted.iter().any(|d| d == p) {
                bad.push((
                    "deleted-test-case".into(),
                    p.into(),
                    format!("{} fewer test cases", -net),
                ));
            }
        }
    }
    let th = rx(
        &THRESH,
        r"(?i)\b([\w.-]*(threshold|coverage|budget|max[\w-]*|min[\w-]*|limit)[\w.-]*)\b\s*[:=]\s*(\d+(?:\.\d+)?)",
    );
    let mut old: BTreeMap<(String, String), f64> = BTreeMap::new();
    let mut new: BTreeMap<(String, String), f64> = BTreeMap::new();
    for (path, sign, line) in &rows {
        for c in th.captures_iter(line) {
            let v: f64 = c[3].parse().unwrap_or(0.0);
            let k = (path.clone(), c[1].to_string());
            if *sign == '-' {
                old.insert(k, v);
            } else {
                new.insert(k, v);
            }
        }
    }
    let up = rx(&LOOSEN_UP, r"(?i)max|budget|limit");
    for (k, vn) in &new {
        if let Some(vo) = old.get(k) {
            let loosen_up = up.is_match(&k.1);
            if (loosen_up && vn > vo) || (!loosen_up && vn < vo) {
                bad.push((
                    "loosened-threshold".into(),
                    k.0.clone(),
                    format!("{} {vo} -> {vn}", k.1),
                ));
            }
        }
    }
    match cfg.get("ratchet.baseline") {
        None => {
            r.out("note  ratchet.baseline in kojo.json is null, so only the diff was checked (the owner runs kojo init --baseline)");
        }
        Some(bl) => {
            let Some(counts) = bl.get("counts").and_then(Value::as_object) else {
                r.out("WORSE unreadable ratchet.baseline in kojo.json");
                r.fix("kojo config   (prints the exact FIX for ratchet.baseline)");
                return r.done(EXIT_RATCHET);
            };
            match tree_counts(&ctx.root) {
                Ok(now) => {
                    for (k, n) in now {
                        if let Some(want) = counts.get(&k).and_then(Value::as_u64) {
                            if n > want {
                                bad.push((
                                    format!("baseline-{k}"),
                                    "kojo.json".into(),
                                    format!("{n} now, baseline {want}"),
                                ));
                            }
                        }
                    }
                }
                Err(e) => {
                    r.out(format!("WORSE unknown: {e}"));
                    r.fix("rerun kojo check ratchet from inside the repo");
                    return r.done(EXIT_RATCHET);
                }
            }
        }
    }
    if bad.is_empty() {
        r.out("OK    ratchet clean (no new skips, ignores, deleted tests or loosened thresholds)");
        return r.done(0);
    }
    r.out(format!("WORSE {} ratchet violation(s)", bad.len()));
    for (k, p, d) in &bad {
        r.out(format!("  - {k} {p} {d}").trim_end().to_string());
    }
    let keys: BTreeSet<&str> = bad.iter().map(|b| b.0.as_str()).collect();
    for k in keys {
        r.fix(match k {
            "skip" => "remove the skip or .only and fix the test; a flaky test goes through diagnosis".to_string(),
            "ts-ignore" => "fix the type error instead of @ts-ignore".into(),
            "ts-expect-error-no-ticket" => "add a card id to the comment: // @ts-expect-error <KEY>-123 <reason>".into(),
            "lint-disable" => "fix the lint finding instead of disabling the rule".into(),
            "deleted-test-file" => format!("git checkout {base} -- <file> (deleting tests needs a spec amendment)"),
            "deleted-test-case" => "restore the removed test cases or get a spec amendment that retires them".into(),
            "loosened-threshold" => "restore the previous threshold value".into(),
            _ => "bring the count back to ratchet.baseline in kojo.json (only the owner refreshes the baseline)".into(),
        });
    }
    r.done(EXIT_RATCHET)
}

// ---------- scope ----------

/// Backticked paths under an "Allowed paths" heading or bold label in a spec.
pub fn spec_allowed(text: &str) -> Vec<String> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static STOP: OnceLock<Regex> = OnceLock::new();
    static TICK: OnceLock<Regex> = OnceLock::new();
    let head = rx(&HEAD, r"(?i)^(?:#+ *|\*\*)Allowed paths:?(?:\*\*)?:?");
    let stop = rx(&STOP, r"^#|^\*\*[A-Z][^*]*:\*\*");
    let tick = rx(&TICK, r"`([^`\s]+)`");
    let mut block = String::new();
    let mut inside = false;
    for line in text.lines() {
        if !inside {
            if let Some(m) = head.find(line) {
                inside = true;
                block.push_str(&line[m.end()..]);
                block.push('\n');
            }
        } else if stop.is_match(line) {
            break;
        } else {
            block.push_str(line);
            block.push('\n');
        }
    }
    tick.captures_iter(&block)
        .map(|c| c[1].to_string())
        .collect()
}

/// Every changed file must sit inside the spec's allowed paths and outside protected paths.
/// The branch diff (merge-base to the working tree, untracked included) touches no protected
/// path: CI workflows, hooks, agent settings, the guard, kojo.json, CODEOWNERS or
/// boundaries.protectedPaths. The same set the guard and the after-command check use.
pub fn protected_paths(ctx: &Ctx, base: Option<&str>) -> Report {
    let mut r = Report::new();
    let base = ctx.base(base);
    let res = merge_base(&ctx.root, &base).and_then(|mb| Ok((touched(&ctx.root, &mb)?, mb)));
    let (files, mb) = match res {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("PROTECTED unknown: {e}"));
            r.fix(format!(
                "git fetch origin && kojo check protected-paths --base {base}"
            ));
            return r.done(EXIT_PROTECTED);
        }
    };
    let prot = crate::guard::ProtectedSet::new(&ctx.root);
    let hits: Vec<(&String, String)> = files
        .iter()
        .filter_map(|f| prot.hit(f).map(|why| (f, why)))
        .collect();
    if hits.is_empty() {
        r.out(format!(
            "protected paths untouched ({} files checked)",
            files.len()
        ));
        return r.done(0);
    }
    r.out(format!(
        "PROTECTED {} protected file(s) changed",
        hits.len()
    ));
    for (f, why) in &hits {
        r.out(format!("  - {f}: {why}"));
    }
    let short = &mb[..mb.len().min(12)];
    let some: Vec<&str> = hits.iter().take(5).map(|(f, _)| f.as_str()).collect();
    r.fix(format!(
        "git checkout {short} -- {}   (protected files change only in an owner PR)",
        some.join(" ")
    ));
    r.done(EXIT_PROTECTED)
}

pub fn scope(ctx: &Ctx, spec: Option<&Path>, allowed: &[String], base: Option<&str>) -> Report {
    let cfg = match ctx.cfg_or_report("DRIFT", EXIT_SCOPE, "protected paths are unknown") {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut r = Report::new();
    let base = ctx.base(base);
    let mut allow: Vec<String> = allowed.to_vec();
    if let Some(s) = spec {
        match std::fs::read_to_string(s) {
            Ok(t) => allow.extend(spec_allowed(&t)),
            Err(e) => {
                r.out(format!("DRIFT unknown: {e}"));
                r.fix("pass the frozen spec file: --spec spec.md");
                return r.done(EXIT_SCOPE);
            }
        }
    }
    if allow.is_empty() {
        r.out("DRIFT unknown: no allowed paths found. Unknown is never in scope.");
        r.fix("add an 'Allowed paths:' line with backticked paths to the spec, or pass --allowed '<glob>'");
        return r.done(EXIT_SCOPE);
    }
    let res = (|| -> Result<(String, BTreeSet<String>), String> {
        let mb = merge_base(&ctx.root, &base)?;
        let files = touched(&ctx.root, &mb)?;
        Ok((mb, files))
    })();
    let (mb, files) = match res {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("DRIFT unknown: {e}"));
            r.fix(format!(
                "git fetch origin && kojo check scope --base {base}"
            ));
            return r.done(EXIT_SCOPE);
        }
    };
    let short = &mb[..mb.len().min(12)];
    let prot = GlobSet::new(
        cfg.strings("boundaries.protectedPaths")
            .iter()
            .map(String::as_str),
    );
    let protected: Vec<&String> = files
        .iter()
        .filter(|f| prot.is_match(f) || always_protected(f))
        .collect();
    if !protected.is_empty() {
        r.out(format!(
            "DRIFT {} protected file(s) changed (boundaries.protectedPaths in kojo.json)",
            protected.len()
        ));
        for f in &protected {
            r.out(format!("  - {f}"));
        }
        let some: Vec<&str> = protected.iter().take(5).map(|s| s.as_str()).collect();
        r.fix(format!(
            "git checkout {short} -- {}   (protected files change only in an owner PR)",
            some.join(" ")
        ));
        return r.done(EXIT_SCOPE);
    }
    let set = GlobSet::new(allow.iter().map(String::as_str));
    let outside: Vec<&String> = files.iter().filter(|f| !set.is_match(f)).collect();
    r.out(format!(
        "files {}, allowed patterns {}",
        files.len(),
        allow.len()
    ));
    if !outside.is_empty() {
        r.out(format!(
            "DRIFT {} file(s) outside allowed paths",
            outside.len()
        ));
        for f in &outside {
            r.out(format!("  - {f}"));
        }
        let some: Vec<&str> = outside.iter().take(5).map(|s| s.as_str()).collect();
        r.fix(format!(
            "git checkout {short} -- {}   (or ask Spec for an amendment that adds the path)",
            some.join(" ")
        ));
        return r.done(EXIT_SCOPE);
    }
    r.out("OK    every changed file is inside allowed paths");
    r.done(0)
}

// ---------- daily proactive card cap ----------

pub struct CapArgs<'a> {
    pub station: &'a str,
    pub state: &'a Path,
    pub cap: Option<u64>,
    pub record: bool,
    pub card: Option<&'a str>,
    /// YYYY-MM-DD; defaults to today in local time (or --utc-offset).
    pub date: Option<String>,
}

/// Today as YYYY-MM-DD in local time, or at a fixed offset like +05:30.
pub fn today(utc_offset: Option<&str>) -> Result<String, String> {
    match utc_offset {
        None => Ok(chrono::Local::now().format("%Y-%m-%d").to_string()),
        Some(o) => {
            let off: chrono::FixedOffset = o
                .parse()
                .map_err(|_| format!("bad --utc-offset {o}, use +05:30 or -08:00"))?;
            Ok(chrono::Utc::now()
                .with_timezone(&off)
                .format("%Y-%m-%d")
                .to_string())
        }
    }
}

/// At most N vertical PRs per initiative. The lowest of the trusted config, the working tree
/// config and `cap` wins, so a branch can tighten the limit but not raise it.
pub fn bundle_cap(ctx: &Ctx, prs: u64, cap: Option<u64>) -> Report {
    let mut r = Report::new();
    let configs = ctx.cfg.iter().chain(&ctx.local);
    let limits = configs.map(KojoConfig::max_initiative_prs).chain(cap);
    let limit = limits.fold(MAX_INITIATIVE_PRS, u64::min);
    if prs <= limit {
        r.out(format!("BUNDLE ok: {prs} of {limit} PRs"));
        return r.done(0);
    }
    r.out(format!("BUNDLE too many PRs: {prs}, limit {limit}"));
    r.fix(format!("merge slices until the initiative has {limit} vertical PRs or fewer, or split it into two initiatives"));
    r.done(EXIT_CAP)
}

/// At most N proactive cards per station per day.
pub fn cap(ctx: &Ctx, a: &CapArgs) -> Report {
    let mut r = Report::new();
    let cap = a
        .cap
        .or_else(|| {
            ctx.cfg
                .as_ref()
                .and_then(|c| c.u64("signals.proactiveDailyCardCap"))
        })
        .unwrap_or(3);
    let day = match &a.date {
        Some(d) => d.clone(),
        None => today(None).unwrap_or_default(),
    };
    let text = std::fs::read_to_string(a.state).unwrap_or_default();
    let used = text
        .lines()
        .filter(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            p.len() >= 2 && p[0] == day && p[1] == a.station
        })
        .count() as u64;
    r.out(format!(
        "{day} {}: {used} of {cap} proactive cards today",
        a.station
    ));
    if used >= cap {
        r.out("CAP   daily cap reached");
        r.fix(format!("append this signal to the {} digest instead of filing a card; it can be filed tomorrow", a.station));
        return r.done(EXIT_CAP);
    }
    if a.record {
        if let Err(e) = append_line(
            a.state,
            &format!("{day} {} {}", a.station, a.card.unwrap_or("-")),
        ) {
            r.out(format!("CAP   unknown: {e}"));
            r.fix("make the --state file writable");
            return r.done(EXIT_CAP);
        }
        r.out(format!("SAVED {day} {}", a.station));
    }
    r.done(0)
}

// ---------- design tokens and forbidden patterns ----------

/// No raw colors, undocumented arbitrary values, transition-all, outline without focus,
/// plus the repo's own forbidden and warn patterns from kojo.json, in added lines.
pub fn tokens(ctx: &Ctx, base: Option<&str>) -> Report {
    static ARB: OnceLock<Regex> = OnceLock::new();
    static FILES: OnceLock<Regex> = OnceLock::new();
    static DEF_TOK: OnceLock<Regex> = OnceLock::new();
    let cfg = match ctx.cfg_or_report("TOKENS", EXIT_TOKENS, "the repo's design rules are unknown")
    {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut r = Report::new();
    let base = ctx.base(base);
    let arb = rx(&ARB, r"\b[a-z][a-z0-9:/-]*-\[[^\]\s]+\]");
    let code_files = rx(&FILES, r"\.(tsx|ts|jsx|js|vue|svelte|css|scss)$");
    let def_tok = rx(
        &DEF_TOK,
        r"(^|/)(globals|tokens?|theme|variables)\.(css|scss)$|(^|/)tailwind\.config\.[cm]?[jt]s$|(^|/)tokens?\.json$",
    );
    let doc_path = cfg
        .str("docs.designGuide")
        .unwrap_or("DESIGN.md")
        .to_string();
    let doc = std::fs::read_to_string(ctx.root.join(&doc_path)).unwrap_or_default();
    let mut allowed: BTreeSet<String> = cfg
        .strings("design.allowedArbitraryValues")
        .into_iter()
        .collect();
    for m in arb.find_iter(&doc) {
        allowed.insert(m.as_str().rsplit(':').next().unwrap_or("").to_string());
    }
    let colors: BTreeSet<String> = cfg
        .strings("design.allowedColors")
        .into_iter()
        .map(|c| c.to_lowercase())
        .collect();
    let raw_colors_ok = cfg.get("design.allowArbitraryColors") == Some(&Value::Bool(true));
    let token_globs = cfg.strings("design.tokenSourcePaths");
    let token_set = GlobSet::new(token_globs.iter().map(String::as_str));
    let is_token = |p: &str| {
        if token_globs.is_empty() {
            def_tok.is_match(p)
        } else {
            token_set.is_match(p)
        }
    };
    type Rule = (String, Regex, String, GlobSet);
    let compile = |key: &str| -> Result<Vec<Rule>, String> {
        let mut out = Vec::new();
        if let Some(a) = cget(&cfg.raw, key).and_then(Value::as_array) {
            for p in a {
                let id = p
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("pattern")
                    .to_string();
                let pat = p.get("pattern").and_then(Value::as_str).unwrap_or("");
                let re = Regex::new(pat).map_err(|e| format!("{key} {id}: {e}"))?;
                let paths: Vec<String> = p
                    .get("paths")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_else(|| vec!["**".into()]);
                let msg = p
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                out.push((id, re, msg, GlobSet::new(paths.iter().map(String::as_str))));
            }
        }
        Ok(out)
    };
    type Inputs = (Rows, BTreeSet<String>, Vec<Rule>, Vec<Rule>);
    let res = (|| -> Result<Inputs, String> {
        let rows = added_removed(&ctx.root, &base)?;
        let mb = merge_base(&ctx.root, &base)?;
        let files = touched(&ctx.root, &mb)?;
        Ok((
            rows,
            files,
            compile("boundaries.forbiddenPatterns")?,
            compile("design.warnPatterns")?,
        ))
    })();
    let (rows, changed_files, banned, warn_rules) = match res {
        Ok(x) => x,
        Err(e) => {
            r.out(format!("TOKENS unknown: {e}"));
            r.fix(format!("git fetch origin, run kojo config to check kojo.json, then rerun kojo check tokens --base {base}"));
            return r.done(EXIT_TOKENS);
        }
    };
    let core: Vec<(&str, Regex, &str)> = vec![
        ("raw-color", Regex::new(r"#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch)\(\s*\d").expect("re"), "use a design token (a CSS variable or scale class from the token file)"),
        ("arbitrary-value", arb.clone(), "use the scale class from the design doc, or document the value in the design doc first"),
        ("transition-all", Regex::new(r"\btransition-all\b|transition:\s*all").expect("re"), "list properties: transition-colors, transition-opacity or transition-transform"),
        ("outline-without-focus", Regex::new(r"\boutline-(?:none|hidden)\b|outline:\s*(?:none|0)\b").expect("re"), "add a visible focus-visible ring on the same element"),
    ];
    let mut bad: Vec<(String, String, String, String)> = Vec::new();
    let mut warns: Vec<(String, String, String, String)> = Vec::new();
    for (path, sign, line) in &rows {
        if *sign != '+' || test_file(path) {
            continue;
        }
        for (id, re, msg, where_) in &banned {
            if where_.is_match(path) {
                for m in re.find_iter(line) {
                    bad.push((path.clone(), id.clone(), m.as_str().into(), msg.clone()));
                }
            }
        }
        if !code_files.is_match(path) || is_token(path) {
            continue;
        }
        for (key, re, hint) in &core {
            if *key == "raw-color" && raw_colors_ok {
                continue;
            }
            for m in re.find_iter(line) {
                let val = m.as_str();
                if *key == "arbitrary-value"
                    && (allowed.contains(val.rsplit(':').next().unwrap_or(""))
                        || val.contains("-[&"))
                {
                    continue;
                }
                if *key == "raw-color"
                    && (colors.contains(&val.to_lowercase())
                        || arb.find_iter(line).any(|a| a.as_str().contains(val)))
                {
                    continue;
                }
                if *key == "outline-without-focus" && line.contains("focus-visible") {
                    continue;
                }
                bad.push((path.clone(), (*key).into(), val.into(), (*hint).into()));
            }
        }
        for (id, re, msg, where_) in &warn_rules {
            if where_.is_match(path) {
                for m in re.find_iter(line) {
                    warns.push((path.clone(), id.clone(), m.as_str().into(), msg.clone()));
                }
            }
        }
    }
    if let Some(t) = changed_files.iter().find(|f| is_token(f)) {
        if !changed_files.contains(&doc_path) {
            bad.push((
                t.clone(),
                "token-without-design-doc".into(),
                "token file changed".into(),
                format!("add the matching {doc_path} entry in the same PR"),
            ));
        }
    }
    for (p, k, v, h) in &warns {
        r.out(format!("warn  {p} {k} {v} ({h})"));
    }
    if bad.is_empty() {
        r.out("OK    no raw colors, undocumented arbitrary values or forbidden patterns in added lines");
        return r.done(0);
    }
    r.out(format!("TOKENS {} finding(s)", bad.len()));
    for (p, k, v, _) in &bad {
        r.out(format!("  - {p} {k} {v}"));
    }
    for (p, _, _, h) in &bad {
        r.fix(format!("{p}: {h}"));
    }
    r.done(EXIT_TOKENS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_normalize_whitespace() {
        let a = spec_hash_input("# T\n**Spec hash:** x\nbody  \r\nmore\n\n").unwrap();
        let b = spec_hash_input("# T\n**Spec hash:** y\nbody\nmore").unwrap();
        assert_eq!(a, b);
        assert!(
            contract_hash_input("<!-- contract:begin -->\n| C1 |\n<!-- contract:end -->").is_ok()
        );
        assert!(contract_hash_input("nothing").is_err());
    }

    #[test]
    fn spec_allowed_paths() {
        let s = "# Spec\n## Allowed paths\n- `src/**`\n- `docs/a.md`\n## Next\n- `nope/**`\n";
        assert_eq!(spec_allowed(s), vec!["src/**", "docs/a.md"]);
        let s = "**Allowed paths:** `a/**`\n**Out of scope:** `b`";
        assert_eq!(spec_allowed(s), vec!["a/**"]);
    }

    #[test]
    fn ratchet_rules() {
        let none = BTreeSet::new();
        assert_eq!(ratchet_hits("it.skip('x')", &none), vec!["skip"]);
        assert_eq!(
            ratchet_hits("// @ts-expect-error ABC-12 reason", &none),
            Vec::<&str>::new()
        );
        assert_eq!(
            ratchet_hits("// @ts-expect-error later", &none),
            vec!["ts-expect-error-no-ticket"]
        );
        assert_eq!(
            ratchet_hits("// eslint-disable-next-line", &none),
            vec!["lint-disable"]
        );
        let off: BTreeSet<&str> = ["skip", "suppress"].into_iter().collect();
        assert!(ratchet_hits("it.skip(); // @ts-ignore", &off).is_empty());
    }

    #[test]
    fn excluded_paths() {
        assert!(excluded("pnpm-lock.yaml"));
        assert!(excluded("a/dist/x.js"));
        assert!(!excluded("src/a.ts"));
    }

    #[test]
    fn infra_rule_uses_catalog() {
        let re = infra_regex();
        assert!(re.is_match(".github/workflows/ci.yml"));
        assert!(re.is_match(".gitlab-ci.yml"));
        assert!(re.is_match("apps/web/vercel.json"));
        assert!(!re.is_match("src/app.ts"));
    }
}

#[cfg(test)]
mod vendor_tests {
    use super::*;
    use crate::protocol::{Actor, GateVerdict, VerdictStatus};

    fn v(station: &str, session: &str, fam: &str) -> GateVerdict {
        GateVerdict {
            gate: station.into(),
            sha: "abc".into(),
            status: VerdictStatus::Pass,
            exit_code: 0,
            actor: Actor {
                station: station.into(),
                session: session.into(),
                model_family: Some(fam.into()),
            },
            fixes: vec![],
        }
    }

    #[test]
    fn required_fails_when_the_makers_family_is_missing() {
        let mut m = v("maker", "m1", "alpha");
        m.actor.model_family = None;
        let vs = [m, v("critic", "c1", "beta")];
        let (why, _) = vendor_check(&VendorRule::Required, &vs, "abc");
        assert_eq!(why.len(), 1, "{why:?}");
        assert!(why[0].0.contains("family is not recorded"), "{why:?}");
        // No Maker verdict at all is the same.
        let (why, _) = vendor_check(&VendorRule::Required, &[v("critic", "c1", "beta")], "abc");
        assert_eq!(why.len(), 1, "{why:?}");
        // Nothing reviewed yet: nothing to separate.
        assert!(vendor_check(&VendorRule::Required, &[], "abc").0.is_empty());
    }

    #[test]
    fn required_blocks_a_reviewer_on_the_makers_family() {
        let vs = [v("maker", "m1", "alpha"), v("critic", "c1", "alpha")];
        let (why, line) = vendor_check(&VendorRule::Required, &vs, "abc");
        assert_eq!(why.len(), 1, "{why:?}");
        assert!(why[0].0.contains("shares the Maker's model family"));
        assert!(line.is_none());
        let vs = [v("maker", "m1", "alpha"), v("critic", "c1", "beta")];
        assert!(vendor_check(&VendorRule::Required, &vs, "abc").0.is_empty());
    }

    #[test]
    fn a_waiver_is_recorded_and_needs_a_reason_and_a_fresh_context() {
        let rule = VendorRule::Waived {
            reason: "one model vendor on this plan".into(),
        };
        let vs = [v("maker", "m1", "alpha"), v("critic", "c1", "alpha")];
        let (why, line) = vendor_check(&rule, &vs, "abc");
        assert!(why.is_empty(), "{why:?}");
        let line = line.expect("the waiver is recorded");
        assert!(
            line.starts_with("WAIVED vendor separation")
                && line.contains("one model vendor")
                && line.contains("fresh-context")
        );
        let same = [v("maker", "m1", "alpha"), v("critic", "m1", "alpha")];
        assert!(vendor_check(&rule, &same, "abc").0[0]
            .0
            .contains("Maker's session"));
        let bare = VendorRule::Waived {
            reason: String::new(),
        };
        assert!(vendor_check(&bare, &vs, "abc").0[0]
            .0
            .contains("without a reason"));
    }

    #[test]
    fn config_reads_the_waiver() {
        let c = serde_json::json!({"review": {"vendorSeparation": "waived", "reason": "single vendor account"}});
        assert_eq!(
            VendorRule::from_config(Some(&c)),
            VendorRule::Waived {
                reason: "single vendor account".into()
            }
        );
        assert_eq!(VendorRule::from_config(None), VendorRule::Required);
        let bad = serde_json::json!({"review": {"vendorSeparation": "waived"}});
        assert!(crate::config::semantic(&bad)
            .iter()
            .any(|d| d.path == "$.review.reason"));
        assert!(!crate::config::semantic(&c)
            .iter()
            .any(|d| d.path == "$.review.reason"));
    }
}
