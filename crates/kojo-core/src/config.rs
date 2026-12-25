//! `kojo.json`: load, validate (schema + invariants + adapters + repo paths), effective view.

use crate::adapters::{self, AdaptersConfig};
use crate::glob::FsIndex;
use crate::report::{Diag, Report};
use crate::schema::{regex_problem, schema, Validator};
use crate::{profiles, CONFIG_NAME};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Hard limits no config can loosen.
pub const MAX_WIP_PRS: u64 = 5;
pub const MAX_SLICE_LINES: u64 = 1000;
pub const MAX_INITIATIVE_PRS: u64 = 4;
/// Actions the human owner alone approves (guardrail G14).
pub const OWNER_ONLY: [&str; 5] = ["merge", "release", "migration", "architecture", "security"];

/// A loaded `kojo.json` with typed accessors over the raw value.
#[derive(Debug, Clone)]
pub struct KojoConfig {
    pub raw: Value,
    pub path: PathBuf,
}

impl KojoConfig {
    pub fn from_value(raw: Value, path: impl Into<PathBuf>) -> Self {
        Self {
            raw,
            path: path.into(),
        }
    }
    /// Value at a dotted path, treating null as absent.
    pub fn get(&self, dotted: &str) -> Option<&Value> {
        cget(&self.raw, dotted)
    }
    pub fn str(&self, dotted: &str) -> Option<&str> {
        self.get(dotted).and_then(Value::as_str)
    }
    pub fn u64(&self, dotted: &str) -> Option<u64> {
        self.get(dotted).and_then(Value::as_u64)
    }
    pub fn strings(&self, dotted: &str) -> Vec<String> {
        self.get(dotted)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn base_branch(&self) -> String {
        self.str("repo.defaultBaseBranch")
            .unwrap_or("staging")
            .to_string()
    }
    pub fn branch_prefix(&self) -> String {
        self.str("repo.branchPrefix").unwrap_or("kojo/").to_string()
    }
    pub fn max_slice_lines(&self) -> u64 {
        self.u64("repo.maxSliceLines")
            .unwrap_or(MAX_SLICE_LINES)
            .min(MAX_SLICE_LINES)
    }
    /// Vertical PRs one initiative may split into.
    pub fn max_initiative_prs(&self) -> u64 {
        self.u64("planning.maxInitiativePrs")
            .unwrap_or(MAX_INITIATIVE_PRS)
            .clamp(1, MAX_INITIATIVE_PRS)
    }
    /// Whether reviewers start while CI runs. CI stays mandatory for merge either way.
    pub fn parallel_review_with_ci(&self) -> bool {
        self.get("review.parallelReviewWithCi")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }
    /// Team key from repo.issueKeyPattern, for example ABC from ^ABC-[0-9]+$.
    pub fn team_key(&self) -> Option<String> {
        team_key_of(self.str("repo.issueKeyPattern").unwrap_or(""))
    }
    pub fn adapters(&self) -> AdaptersConfig {
        AdaptersConfig::from_config(&self.raw).0
    }
}

/// Team key from an issue key regex.
pub fn team_key_of(pattern: &str) -> Option<String> {
    let rx = Regex::new(r"^\^?([A-Z][A-Z0-9]{1,9})-").expect("static regex");
    rx.captures(pattern).map(|c| c[1].to_string())
}

/// Value at a dotted path, treating null as absent.
pub fn cget<'a>(v: &'a Value, dotted: &str) -> Option<&'a Value> {
    let mut node = v;
    for k in dotted.split('.') {
        node = node.get(k)?;
    }
    (!node.is_null()).then_some(node)
}

/// Load `kojo.json` at the repo root. Fails closed with a FIX report.
pub fn load(root: &Path) -> Result<KojoConfig, Report> {
    let p = root.join(CONFIG_NAME);
    let mut r = Report::new();
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(_) => {
            r.out(format!(
                "CONFIG missing: no {CONFIG_NAME} at the repo root {}",
                root.display()
            ));
            r.fix("run: kojo init   (writes kojo.json at the repo root, never overwrites), then kojo config --repo-root .");
            return Err(r.done(1));
        }
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => Ok(KojoConfig::from_value(v, p)),
        Ok(_) => {
            r.out(format!(
                "CONFIG unreadable: {} (top level must be an object)",
                p.display()
            ));
            r.fix(format!(
                "kojo config {}   (prints one exact FIX line per problem)",
                p.display()
            ));
            Err(r.done(1))
        }
        Err(e) => {
            r.out(format!("CONFIG unreadable: {} ({e})", p.display()));
            r.fix(format!(
                "kojo config {}   (prints one exact FIX line per problem)",
                p.display()
            ));
            Err(r.done(1))
        }
    }
}

/// Schema, then (only when the schema passes) semantic checks, invariants and adapters.
pub fn validate_value(cfg: &Value) -> Vec<Diag> {
    let v = Validator::new(schema());
    let mut errs = Vec::new();
    v.validate(cfg, schema(), "$", &mut errs);
    // Every key and string, notes and unknown subtrees included, is scanned for secrets.
    let mut hits = Vec::new();
    crate::schema::secret_scan(cfg, "$", &mut hits);
    for (path, l) in hits {
        if !errs
            .iter()
            .any(|e| e.path == path && e.msg.contains("secret"))
        {
            errs.push(Diag::error(
                &path,
                format!("value looks like a secret ({l})"),
                format!("remove it from {path}. Store only env var NAMES, never values"),
            ));
        }
    }
    if cfg.is_object() && errs.is_empty() {
        errs.extend(invariants(cfg));
        errs.extend(crate::station_models::check(cfg));
        errs.extend(semantic(cfg));
        errs.extend(adapters::check(cfg));
        errs.extend(profiles::check(cfg));
    }
    errs.extend(profiles::merge_modes(cfg));
    errs
}

/// The hard invariants, checked in code as well as in the schema (defense in depth).
pub fn invariants(cfg: &Value) -> Vec<Diag> {
    let mut e = Vec::new();
    if cget(cfg, "repo.allowAutoMerge") != Some(&Value::Bool(false)) {
        e.push(Diag::error(
            "$.repo.allowAutoMerge",
            "INVARIANT violated: must be false. Kojo never merges.",
            "set $.repo.allowAutoMerge to false",
        ));
    }
    // Plain `get`, not `cget`: a key set to null is present and wrong.
    let governance = cfg.get("governance");
    if governance
        .and_then(|g| g.get("downstreamMayWaitOnHuman"))
        .is_some_and(|v| v != &Value::Bool(false))
    {
        e.push(Diag::error(
            "$.governance.downstreamMayWaitOnHuman",
            "INVARIANT violated: must be false. Escalations go to the interface station.",
            "set $.governance.downstreamMayWaitOnHuman to false",
        ));
    }
    if governance
        .and_then(|g| g.get("ownerOnly"))
        .is_some_and(|v| v != &serde_json::json!(OWNER_ONLY))
    {
        e.push(Diag::error(
            "$.governance.ownerOnly",
            "INVARIANT violated: the human owner's actions cannot change.",
            format!(
                "set $.governance.ownerOnly to {}",
                serde_json::json!(OWNER_ONLY)
            ),
        ));
    }
    let kinds = [
        "prod-signal",
        "telemetry",
        "metrics",
        "benchmark",
        "bug-repro",
        "inquiry-brief",
    ];
    for (pointer, want) in [
        ("/planning/evidence/required", Value::from(true)),
        ("/planning/evidence/kinds", Value::from(kinds.to_vec())),
        ("/planning/specPlacement/remoteOnly", Value::from(true)),
    ] {
        if cfg.pointer(pointer).is_some_and(|v| *v != want) {
            let path = format!("${}", pointer.replace('/', "."));
            e.push(Diag::error(
                &path,
                format!("INVARIANT violated: must be {want}."),
                format!("set {path} to {want}"),
            ));
        }
    }
    if cget(cfg, "repo.maxWipPrs")
        .and_then(Value::as_u64)
        .is_some_and(|n| n > MAX_WIP_PRS)
    {
        e.push(Diag::error(
            "$.repo.maxWipPrs",
            format!("above the hard cap {MAX_WIP_PRS}"),
            format!("set $.repo.maxWipPrs to {MAX_WIP_PRS} or less"),
        ));
    }
    if cget(cfg, "repo.maxSliceLines")
        .and_then(Value::as_u64)
        .is_some_and(|n| n > MAX_SLICE_LINES)
    {
        e.push(Diag::error(
            "$.repo.maxSliceLines",
            format!("above the hard cap {MAX_SLICE_LINES}"),
            format!("set $.repo.maxSliceLines to {MAX_SLICE_LINES} or less"),
        ));
    }
    if cget(cfg, "planning.maxInitiativePrs")
        .and_then(Value::as_u64)
        .is_some_and(|n| n > MAX_INITIATIVE_PRS)
    {
        e.push(Diag::error(
            "$.planning.maxInitiativePrs",
            format!("above the hard cap {MAX_INITIATIVE_PRS}"),
            format!("set $.planning.maxInitiativePrs to {MAX_INITIATIVE_PRS} or less"),
        ));
    }
    for key in ["protectedPaths", "tier0BlockedPaths"] {
        let has = cget(cfg, &format!("boundaries.{key}"))
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x == CONFIG_NAME));
        if !has {
            e.push(Diag::error(
                format!("$.boundaries.{key}"),
                "missing a required entry \"kojo.json\"",
                format!("add \"kojo.json\" to $.boundaries.{key}"),
            ));
        }
    }
    for list in ["boundaries.forbiddenPatterns", "design.warnPatterns"] {
        if let Some(a) = cget(cfg, list).and_then(Value::as_array) {
            for (i, p) in a.iter().enumerate() {
                if let Some(rx) = p.get("pattern").and_then(Value::as_str) {
                    if let Some(prob) = regex_problem(rx) {
                        e.push(Diag::error(
                            format!("$.{list}[{i}].pattern"),
                            format!("bad regex: {prob}"),
                            "rewrite it as a portable regex (RE2 syntax)",
                        ));
                    }
                }
            }
        }
    }
    e
}

/// Cross-field checks the schema cannot express.
pub fn semantic(cfg: &Value) -> Vec<Diag> {
    let mut errs = Vec::new();
    let strs = |p: &str| -> BTreeSet<String> {
        cget(cfg, p)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    };
    if cget(cfg, "review.vendorSeparation").and_then(Value::as_str) == Some("waived")
        && cget(cfg, "review.reason")
            .and_then(Value::as_str)
            .is_none_or(|r| r.trim().chars().count() < 10)
    {
        errs.push(Diag::error(
            "$.review.reason",
            "vendor separation is waived without a reason",
            "add review.reason (at least 10 characters: why one model vendor) or set review.vendorSeparation to \"required\"",
        ));
    }
    for g in
        strs("boundaries.tier0EligiblePaths").intersection(&strs("boundaries.tier0BlockedPaths"))
    {
        errs.push(Diag::error(
            "$.boundaries",
            format!("glob \"{g}\" is in both tier0EligiblePaths and tier0BlockedPaths"),
            format!("remove \"{g}\" from tier0EligiblePaths (blocked always wins)"),
        ));
    }
    if let Some(vps) = cget(cfg, "design.viewports").and_then(Value::as_array) {
        let names: Vec<&str> = vps
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        let dups: BTreeSet<&str> = names
            .iter()
            .copied()
            .filter(|n| names.iter().filter(|x| x == &n).count() > 1)
            .collect();
        for n in dups {
            errs.push(Diag::error(
                "$.design.viewports",
                format!("duplicate viewport name \"{n}\""),
                "give each viewport a unique name",
            ));
        }
    }
    if let Some(b) = cget(cfg, "ratchet.baseline") {
        if let (Some(c), Some(m)) = (
            b.get("counts").and_then(Value::as_object),
            b.get("metrics").and_then(Value::as_object),
        ) {
            for t in strs("ratchet.trackedMetrics") {
                if !c.contains_key(&t) && !m.contains_key(&t) {
                    errs.push(Diag::error(
                        "$.ratchet.trackedMetrics",
                        format!("metric \"{t}\" is tracked but missing from ratchet.baseline"),
                        format!("add \"{t}\" to ratchet.baseline.metrics (or counts), or remove it from trackedMetrics"),
                    ));
                }
            }
        }
    }
    errs
}

/// Paths the config names must exist under the repo root.
pub fn check_repo_paths(cfg: &Value, root: &Path) -> Vec<Diag> {
    let mut errs = Vec::new();
    let need = |errs: &mut Vec<Diag>, key: &str, label: &str, dir: bool| {
        if let Some(rel) = cget(cfg, key).and_then(Value::as_str) {
            let full = root.join(rel);
            let ok = if dir { full.is_dir() } else { full.is_file() };
            if !ok {
                errs.push(Diag::error(
                    format!("$.{key}"),
                    format!("{label} \"{rel}\" does not exist at {}", full.display()),
                    format!("create {rel}, or point $.{key} at the existing path, or set it to null if the repo has none"),
                ));
            }
        }
    };
    need(&mut errs, "docs.agentsGuide", "agent guide", false);
    need(&mut errs, "docs.designGuide", "design guide", false);
    need(&mut errs, "docs.decisionsIndex", "decisions index", false);
    need(
        &mut errs,
        "docs.platformLimits",
        "platform limits file",
        false,
    );
    need(&mut errs, "docs.qualityFile", "quality file", false);
    need(&mut errs, "docs.prTemplate", "PR template", false);
    need(&mut errs, "docs.decisionsDir", "decisions dir", true);
    need(&mut errs, "docs.proceduresDir", "procedures dir", true);
    if !root.join(CONFIG_NAME).is_file() {
        errs.push(Diag::error(
            "$",
            format!("no kojo.json at the repo root {}", root.display()),
            "run: kojo init (writes kojo.json at the repo root, never overwrites)",
        ));
    }
    if cget(cfg, "ratchet.baseline").is_none() {
        errs.push(Diag::error("$.ratchet.baseline", "not captured yet (null)", "run: kojo init --baseline (fills ratchet.baseline in kojo.json from the base branch tip)"));
    }
    let idx = FsIndex::build(root);
    for key in [
        "design.tokenSourcePaths",
        "design.componentLibraryPaths",
        "boundaries.primitiveDirs",
    ] {
        if let Some(a) = cget(cfg, key).and_then(Value::as_array) {
            for (i, g) in a.iter().enumerate() {
                if let Some(g) = g.as_str() {
                    if !idx.matches(g) {
                        errs.push(Diag::error(
                            format!("$.{key}[{i}]"),
                            format!("\"{g}\" matches nothing under the repo root"),
                            "fix the path, or remove it from the list if the repo does not have it",
                        ));
                    }
                }
            }
        }
    }
    for key in ["protectedPaths", "tier0EligiblePaths", "tier0BlockedPaths"] {
        if let Some(a) = cget(cfg, &format!("boundaries.{key}")).and_then(Value::as_array) {
            for (i, g) in a.iter().enumerate() {
                if let Some(g) = g.as_str() {
                    if g != CONFIG_NAME && !idx.matches(g) {
                        errs.push(Diag::warn(
                            format!("$.boundaries.{key}[{i}]"),
                            format!("\"{g}\" matches nothing right now"),
                            "fine if the area does not exist yet. Otherwise fix the glob",
                        ));
                    }
                }
            }
        }
    }
    errs
}

/// Schema defaults filled in, plus the effective adapters (derived for 1.x files).
pub fn effective(cfg: &Value) -> Value {
    let v = Validator::new(schema());
    let mut out = v.effective(cfg, schema());
    if let Some(o) = out.as_object_mut() {
        o.insert(
            "adapters".into(),
            AdaptersConfig::from_config(cfg).0.to_value(),
        );
    }
    out
}

/// `kojo config`: 0 valid, 1 invalid, 2 unreadable.
pub fn run(config_path: &Path, repo_root: Option<&Path>, print_effective: bool) -> Report {
    let mut r = Report::new();
    let text = match std::fs::read_to_string(config_path) {
        Ok(t) => t,
        Err(_) => {
            r.out(format!("ERROR {}: file not found", config_path.display()));
            r.fix("run kojo init to create kojo.json at the repo root");
            return r.done(2);
        }
    };
    let cfg: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            r.out(format!(
                "ERROR {}: not valid JSON ({e})",
                config_path.display()
            ));
            r.fix("fix the JSON syntax (no comments, no trailing commas)");
            return r.done(1);
        }
    };
    let mut errs = validate_value(&cfg);
    if let Some(root) = repo_root {
        if cfg.is_object() && errs.iter().all(|e| !e.is_error()) {
            errs.extend(check_repo_paths(&cfg, root));
        }
    }
    for e in &errs {
        r.diag(e);
    }
    let hard = errs.iter().filter(|e| e.is_error()).count();
    if hard > 0 {
        r.out(format!(
            "FAIL: {hard} error(s), {} warning(s)",
            errs.len() - hard
        ));
        return r.done(1);
    }
    let ver = cfg
        .get("schemaVersion")
        .and_then(Value::as_str)
        .unwrap_or("?");
    r.out(format!(
        "OK: {} is valid (schemaVersion {ver}){}",
        config_path.display(),
        if repo_root.is_some() {
            "; paths checked"
        } else {
            ""
        }
    ));
    if print_effective {
        r.out(serde_json::to_string_pretty(&effective(&cfg)).unwrap_or_default());
    }
    r.done(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::starter;
    use serde_json::json;

    #[test]
    fn starter_passes_everything() {
        assert!(validate_value(&starter()).is_empty());
    }

    #[test]
    fn invariants_fail_with_fix_lines() {
        let mut c = starter();
        c["repo"]["allowAutoMerge"] = json!(true);
        c["repo"]["maxWipPrs"] = json!(9);
        c["repo"]["maxSliceLines"] = json!(5000);
        c["boundaries"]["protectedPaths"] = json!([".github/workflows/**"]);
        c["boundaries"]["forbiddenPatterns"] =
            json!([{"id":"x","pattern":"(?=a)","paths":["**"],"message":"m"}]);
        let errs = validate_value(&c);
        let text: String = errs
            .iter()
            .map(|e| format!("{} {} | ", e.msg, e.fix))
            .collect();
        assert!(text.contains("INVARIANT"), "{text}");
        assert!(text.contains("maximum 5"), "{text}");
        assert!(text.contains("maximum 1000"), "{text}");
        assert!(text.contains("kojo.json"), "{text}");
        assert!(text.contains("bad regex"), "{text}");
        assert!(errs.iter().all(|e| !e.fix.is_empty()));
    }

    fn assert_planning_invariant(planning: Value, path: &str) {
        let mut c = starter();
        c["planning"] = planning;
        for errs in [invariants(&c), validate_value(&c)] {
            assert_eq!(errs.len(), 1, "{c}: {errs:?}");
            assert_eq!(errs[0].path, path);
            assert!(errs[0].msg.contains("INVARIANT"), "{errs:?}");
            assert!(errs[0].lines()[1].starts_with("FIX: set "), "{errs:?}");
        }
    }

    #[test]
    fn planning_invariant_evidence_cannot_be_turned_off() {
        for bad in [json!(false), json!("true"), json!(null)] {
            assert_planning_invariant(
                json!({"evidence": {"required": bad}}),
                "$.planning.evidence.required",
            );
        }
    }

    #[test]
    fn planning_invariant_evidence_kinds_are_fixed() {
        for bad in [
            json!([]),
            json!(["prod-signal"]),
            json!([
                "telemetry",
                "prod-signal",
                "metrics",
                "benchmark",
                "bug-repro",
                "inquiry-brief"
            ]),
            json!([
                "prod-signal",
                "telemetry",
                "metrics",
                "benchmark",
                "bug-repro",
                "inquiry-brief",
                "opinion"
            ]),
        ] {
            assert_planning_invariant(
                json!({"evidence": {"kinds": bad}}),
                "$.planning.evidence.kinds",
            );
        }
    }

    #[test]
    fn planning_invariant_spec_stays_remote_only() {
        assert_planning_invariant(
            json!({"specPlacement": {"remoteOnly": false}}),
            "$.planning.specPlacement.remoteOnly",
        );
    }

    #[test]
    fn planning_invariant_absent_empty_and_defaults_pass() {
        let mut c = starter();
        c.as_object_mut().unwrap().remove("planning");
        assert!(validate_value(&c).is_empty());
        for planning in [
            json!({}),
            json!({"evidence": {}, "specPlacement": {}}),
            json!({
                "evidence": {
                    "required": true,
                    "kinds": [
                        "prod-signal",
                        "telemetry",
                        "metrics",
                        "benchmark",
                        "bug-repro",
                        "inquiry-brief"
                    ]
                },
                "specPlacement": {"remoteOnly": true}
            }),
        ] {
            c["planning"] = planning;
            let errs = validate_value(&c);
            assert!(errs.is_empty(), "{c}: {errs:?}");
        }
    }

    #[test]
    fn governance_invariant_accepts_absent_empty_and_fixed_values() {
        for g in [
            json!({}),
            json!({"downstreamMayWaitOnHuman": false, "ownerOnly": OWNER_ONLY}),
        ] {
            let mut c = starter();
            assert!(invariants(&c).is_empty());
            c["governance"] = g;
            assert!(invariants(&c).is_empty(), "{c}");
            assert!(validate_value(&c).is_empty(), "{c}");
        }
    }

    #[test]
    fn governance_invariant_holds_without_the_schema_check() {
        for (key, bad) in [
            ("downstreamMayWaitOnHuman", json!(true)),
            ("downstreamMayWaitOnHuman", Value::Null),
            ("ownerOnly", json!(["merge"])),
            (
                "ownerOnly",
                json!(["release", "merge", "migration", "architecture", "security"]),
            ),
            ("ownerOnly", Value::Null),
        ] {
            let mut c = starter();
            c["governance"] = json!({ key: bad.clone() });
            let errs = invariants(&c);
            assert_eq!(errs.len(), 1, "{key}={bad}: {errs:?}");
            assert_eq!(errs[0].path, format!("$.governance.{key}"));
            assert!(errs[0].msg.contains("INVARIANT") && !errs[0].fix.is_empty());
        }
    }

    #[test]
    fn versions_are_backward_compatible() {
        for v in ["1.0.0", "1.1.0", "2.0.0"] {
            let mut c = starter();
            c["schemaVersion"] = json!(v);
            if v != "2.0.0" {
                c.as_object_mut().unwrap().remove("adapters");
            }
            assert!(validate_value(&c).is_empty(), "{v}");
        }
        let mut c = starter();
        c["schemaVersion"] = json!("3.0.0");
        assert!(!validate_value(&c).is_empty());
    }

    #[test]
    fn unknown_key_suggests_spelling() {
        let mut c = starter();
        c["repo"]["maxWipPr"] = json!(3);
        let errs = validate_value(&c);
        assert!(
            errs.iter()
                .any(|e| e.msg.contains("Did you mean \"maxWipPrs\"")),
            "{errs:?}"
        );
    }

    #[test]
    fn team_key() {
        assert_eq!(team_key_of("^ABC-[0-9]+$").as_deref(), Some("ABC"));
        assert_eq!(team_key_of("^[A-Z]+-[0-9]+$"), None);
    }
    #[test]
    fn team_key_is_read_from_the_configured_pattern() {
        assert_eq!(team_key_of("^APP-[0-9]+$").as_deref(), Some("APP"));
        assert_eq!(team_key_of("APP-[0-9]+").as_deref(), Some("APP"));
        let c = KojoConfig::from_value(
            serde_json::json!({"repo": {"issueKeyPattern": "^APP-[0-9]+$"}}),
            "kojo.json",
        );
        assert_eq!(c.team_key().as_deref(), Some("APP"));
        let none = KojoConfig::from_value(serde_json::json!({"repo": {}}), "kojo.json");
        assert_eq!(
            none.team_key(),
            None,
            "no team key is assumed when the config has none"
        );
    }

    #[test]
    fn effective_fills_adapters() {
        let mut c = starter();
        c.as_object_mut().unwrap().remove("adapters");
        let e = effective(&c);
        assert_eq!(e["adapters"]["queue"]["kind"], "local");
    }
}
