//! Per station model settings (`stations`) and their `bannedModels` patterns.

use crate::glob::{expand_braces, glob_problem, glob_regex};
use crate::report::Diag;
use crate::stations;
use regex::{Regex, RegexBuilder};
use serde_json::Value;
use std::collections::BTreeSet;

const MODEL_FIELDS: [&str; 4] = ["model", "fallback", "advisoryModel", "subagentModels"];

/// Case-insensitive, and `*` crosses '/', so a prefix or a new spelling cannot dodge a ban.
fn ban_regexes(pattern: &str) -> Result<Vec<Regex>, &'static str> {
    if let Some(p) = glob_problem(pattern) {
        return Err(p);
    }
    expand_braces(pattern)
        .iter()
        .map(|g| {
            let rx = glob_regex(g);
            // glob_regex answers an uncompilable glob with a never-matching regex.
            if rx.as_str() == r"^\z.never$" {
                return Err("does not compile");
            }
            RegexBuilder::new(&rx.as_str().replace("[^/]", "."))
                .case_insensitive(true)
                .dot_matches_new_line(true)
                .build()
                .map_err(|_| "does not compile")
        })
        .collect()
}

fn list<'a>(entry: Option<&'a Value>, field: &str) -> &'a [Value] {
    entry
        .and_then(|e| e.get(field))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A station's effective models (its own field, else defaults) against its own and the
/// default bans.
pub fn check(cfg: &Value) -> Vec<Diag> {
    let mut errs = Vec::new();
    let Some(all) = cfg.get("stations").and_then(Value::as_object) else {
        return errs;
    };
    for (station, entry) in all {
        for (i, g) in list(Some(entry), "bannedModels").iter().enumerate() {
            if let Err(p) = ban_regexes(g.as_str().unwrap_or("")) {
                let path = format!("$.stations.{station}.bannedModels[{i}]");
                errs.push(Diag::error(
                    &path,
                    format!("bad pattern: {p}"),
                    format!("rewrite {path} as a glob, for example *-preview, or remove it"),
                ));
            }
        }
    }
    let defaults = all.get("defaults");
    let mut seen = BTreeSet::new();
    // defaults comes first so an inherited value is reported once, where it is written.
    for station in ["defaults"].into_iter().chain(stations::names()) {
        let Some(entry) = all.get(station) else {
            continue;
        };
        let bans: Vec<Regex> = list(Some(entry), "bannedModels")
            .iter()
            .chain(list(defaults, "bannedModels"))
            .filter_map(Value::as_str)
            .filter_map(|g| ban_regexes(g).ok())
            .flatten()
            .collect();
        for field in MODEL_FIELDS {
            let (owner, value) = match (entry.get(field), defaults.and_then(|d| d.get(field))) {
                (Some(v), _) => (station, v),
                (None, Some(v)) => ("defaults", v),
                (None, None) => continue,
            };
            let base = format!("$.stations.{owner}.{field}");
            let models: Vec<(String, &str)> = match value {
                Value::Array(a) => a
                    .iter()
                    .enumerate()
                    .filter_map(|(i, m)| Some((format!("{base}[{i}]"), m.as_str()?)))
                    .collect(),
                v => v.as_str().map(|m| (base, m)).into_iter().collect(),
            };
            for (path, model) in models {
                if bans.iter().any(|b| b.is_match(model.trim())) && seen.insert(path.clone()) {
                    errs.push(Diag::error(
                        &path,
                        format!("model \"{model}\" is banned for {station}"),
                        format!("set {path} to a model that no bannedModels pattern matches"),
                    ));
                }
            }
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banned_globs_ignore_case_and_cross_slashes() {
        let hit = |g: &str, m: &str| ban_regexes(g).unwrap().iter().any(|r| r.is_match(m));
        assert!(hit("*-mini", "Group/Large-MINI"));
        assert!(hit("alt/*", "ALT/a/b"));
        assert!(hit("**/draft", "draft"));
        assert!(hit("{old,beta}-?", "Beta-2"));
        assert!(!hit("*-mini", "mini-large"));
        for bad in ["", "!x", "a{b", "[z-a]"] {
            assert!(ban_regexes(bad).is_err(), "{bad}");
        }
    }
}
