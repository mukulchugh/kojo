//! Ratchet baseline: exact counts of skips and suppressions that may fall but never rise.

use crate::git;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Count rules, keyed like `ratchet.baseline.counts`. One count per matching line.
pub const COUNT_PATTERNS: [(&str, &str); 3] = [
    (
        "skippedTests",
        r"(it|test|describe|context)\.(skip|todo)\(|(^|[^A-Za-z0-9_.])x(it|describe|test)\(|\.only\(|@pytest\.mark\.skip|t\.Skip\(|#\[ignore\]",
    ),
    (
        "typeSuppressions",
        r"@ts-ignore|@ts-nocheck|@ts-expect-error|# *type: *ignore",
    ),
    (
        "lintSuppressions",
        r"eslint-disable|biome-ignore|oxlint-disable|# *noqa|# *pylint: *disable|//nolint|#\[allow\(",
    ),
];

/// Counts that come from a repo command instead of a scan.
pub const COMMAND_COUNTS: [(&str, &str); 2] = [
    ("a11yViolations", "commands.a11yTest"),
    ("guideBudgetViolations", "docs.guideBudgetCommand"),
];

/// Count matching lines across tracked files (Markdown and kojo.json excluded), in parallel.
pub fn tree_counts(root: &Path) -> Result<BTreeMap<String, u64>, String> {
    let files =
        git::ls_files(root).ok_or_else(|| format!("{} is not a git repo", root.display()))?;
    let files: Vec<String> = files
        .into_iter()
        .filter(|f| !f.ends_with(".md") && f != crate::CONFIG_NAME)
        .collect();
    let rules: Vec<(&str, Regex)> = COUNT_PATTERNS
        .iter()
        .map(|(k, p)| (*k, Regex::new(p).expect("static regex")))
        .collect();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let chunk = files.len().div_ceil(workers).max(1);
    let partials: Vec<BTreeMap<String, u64>> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let rules = &rules;
                s.spawn(move || {
                    let mut m: BTreeMap<String, u64> = BTreeMap::new();
                    for f in part {
                        let Ok(bytes) = std::fs::read(root.join(f)) else {
                            continue;
                        };
                        if bytes.contains(&0) {
                            continue;
                        }
                        let text = String::from_utf8_lossy(&bytes);
                        for line in text.lines() {
                            for (k, rx) in rules {
                                if rx.is_match(line) {
                                    *m.entry((*k).to_string()).or_default() += 1;
                                }
                            }
                        }
                    }
                    m
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let mut total: BTreeMap<String, u64> = COUNT_PATTERNS
        .iter()
        .map(|(k, _)| ((*k).to_string(), 0))
        .collect();
    for p in partials {
        for (k, v) in p {
            *total.entry(k).or_default() += v;
        }
    }
    Ok(total)
}

/// Build a fresh `ratchet.baseline` for the repo at HEAD. Command-based counts keep their
/// previous value (Kojo never runs repo commands while writing config). Returns (baseline, notes).
pub fn capture(root: &Path, cfg: &Value) -> Result<(Value, Vec<String>), String> {
    let sha = git::git_line(root, &["rev-parse", "HEAD"]);
    if sha.len() != 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("no commit at HEAD; commit at least once first".into());
    }
    let mut counts = tree_counts(root)?;
    let prev = cfg.pointer("/ratchet/baseline").filter(|v| v.is_object());
    let prev_counts = prev
        .and_then(|p| p.get("counts"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut notes = Vec::new();
    for (key, cmd_path) in COMMAND_COUNTS {
        let keep = prev_counts.get(key).and_then(Value::as_u64).unwrap_or(0);
        counts.insert(key.to_string(), keep);
        notes.push(format!(
            "{key}: from {cmd_path}, not run while writing config; {} {keep}",
            if prev_counts.contains_key(key) {
                "kept previous"
            } else {
                "recorded"
            }
        ));
    }
    let order = [
        "skippedTests",
        "typeSuppressions",
        "lintSuppressions",
        "a11yViolations",
        "guideBudgetViolations",
    ];
    let mut c = Map::new();
    for k in order {
        c.insert(k.into(), json!(counts.get(k).copied().unwrap_or(0)));
    }
    let metrics = prev
        .and_then(|p| p.get("metrics"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let now = chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string();
    Ok((
        json!({"capturedAt": now, "commitSha": sha, "counts": Value::Object(c), "metrics": metrics}),
        notes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_count_expected_lines() {
        let rules: Vec<(&str, Regex)> = COUNT_PATTERNS
            .iter()
            .map(|(k, p)| (*k, Regex::new(p).unwrap()))
            .collect();
        let hit = |k: &str, l: &str| rules.iter().find(|(n, _)| *n == k).unwrap().1.is_match(l);
        assert!(hit("skippedTests", "it.skip('x', () => {})"));
        assert!(hit("skippedTests", " xit('x')"));
        assert!(!hit("skippedTests", "exit(1)"));
        assert!(hit("typeSuppressions", "// @ts-ignore"));
        assert!(hit("lintSuppressions", "// eslint-disable-next-line"));
    }
}
