//! Per station model settings (`stations`): the built-in defaults, the models Kojo never runs
//! and the `bannedModels` patterns a config adds.

use crate::glob::{expand_braces, glob_problem, glob_regex};
use crate::report::Diag;
use crate::stations;
use regex::{Regex, RegexBuilder};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// Every field that names a model, as a JSON pointer inside a station.
const MODEL_FIELDS: [&str; 8] = [
    "/model",
    "/fallback",
    "/advisoryModel",
    "/subagentModels",
    "/routing/complexBackend",
    "/routing/complexUi",
    "/routing/deepDebugging",
    "/routing/fastScoped",
];

/// Models Kojo never runs, in any spelling and with any prefix. `kojo_config.py` holds the same text.
const HARD_BANS: &str = r"gemini[^a-z0-9]*(3([^0-9]|$)|2[^a-z0-9]?5([^0-9]|$)|(4[^a-z0-9]*)?(hydrogen|argon))|(^|[^a-z])fable";

/// Why Kojo never runs this model, if it does not.
pub fn hard_ban_reason(model: &str) -> Option<&'static str> {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(HARD_BANS).expect("static regex"))
        .is_match(&model.to_ascii_lowercase())
        .then_some("Gemini 3, Gemini 2.5, Gemini 4 hydrogen and argon, and Fable are not allowed")
}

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

/// The model a station runs, and what to try when it is not available.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedModel {
    pub model: String,
    pub fallback: Vec<String>,
    /// How many Maker sessions may build at once.
    pub max_parallel_makers: u64,
}

/// The model for `station`, or for one kind of PR (`complex-ui` and `complexUi` both work).
/// The station's own setting wins, then `stations.defaults`, then the starter config.
pub fn resolve_model(
    cfg: Option<&Value>,
    station: &str,
    use_case: Option<&str>,
) -> Result<ResolvedModel, String> {
    if !stations::names().contains(&station) {
        return Err(format!("unknown station {station}"));
    }
    let own = cfg.and_then(|c| c["stations"].get(station));
    let defaults = cfg.and_then(|c| c["stations"].get("defaults"));
    let starter = &crate::schema::starter()["stations"][station];
    let layers = [own, defaults, Some(starter)];
    let value = |at: &str| layers.iter().flatten().find_map(|v| v.pointer(at));
    let set = |at: &str| -> Vec<String> {
        let text = |v: &Value| v.as_str().map(String::from);
        match value(at) {
            Some(Value::Array(a)) => a.iter().filter_map(text).collect(),
            v => v.and_then(text).into_iter().collect(),
        }
    };
    let plain = |s: &str| s.replace(['-', '_'], "").to_ascii_lowercase();
    let at = match use_case.map(|case| plain(&format!("/routing/{case}"))) {
        Some(want) => MODEL_FIELDS.into_iter().find(|f| plain(f) == want).ok_or(
            "unknown use case, use complex-backend, complex-ui, deep-debugging or fast-scoped",
        )?,
        None if station == "maker" && value("/model").is_none() => "/routing/complexBackend",
        None => "/model",
    };
    let mut models = set(at);
    if models.is_empty() {
        let at = at.replace('/', ".");
        return Err(format!("no model set at stations.{station}{at}"));
    }
    if use_case.is_none() {
        models.extend(set("/fallback"));
    }
    // A starter model must pass the config's own bans too.
    let bans = |entry| list(entry, "bannedModels");
    let chosen = json!({"subagentModels": models, "bannedModels": bans(own)});
    let probe =
        json!({"stations": {station: chosen, "defaults": {"bannedModels": bans(defaults)}}});
    if let Some(e) = check(&probe).first() {
        return Err(e.msg.clone());
    }
    let limit = value("/maxParallelMakers").and_then(Value::as_u64);
    Ok(ResolvedModel {
        fallback: models.split_off(1),
        model: models.remove(0),
        max_parallel_makers: limit.unwrap_or(10),
    })
}

/// A station's effective models (its own field, else defaults) against the hard, own and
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
            let inherited = defaults.and_then(|d| d.pointer(field));
            let (owner, value) = match (entry.pointer(field), inherited) {
                (Some(v), _) => (station, v),
                (None, Some(v)) => ("defaults", v),
                (None, None) => continue,
            };
            let base = format!("$.stations.{owner}{}", field.replace('/', "."));
            let models: Vec<(String, &str)> = match value {
                Value::Array(a) => a
                    .iter()
                    .enumerate()
                    .filter_map(|(i, m)| Some((format!("{base}[{i}]"), m.as_str()?)))
                    .collect(),
                v => v.as_str().map(|m| (base, m)).into_iter().collect(),
            };
            for (path, model) in models {
                let banned = hard_ban_reason(model).is_some()
                    || bans.iter().any(|b| b.is_match(model.trim()));
                if banned && seen.insert(path.clone()) {
                    errs.push(Diag::error(
                        &path,
                        format!("model \"{model}\" is banned for {station}"),
                        format!("set {path} to a model that no ban matches"),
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

    #[test]
    fn hard_banned_models_rejected_everywhere() {
        let allowed = "gemini-4-neon gemini-4-carbon gemini-helium chatgpt-astra chatgpt-sol \
            claude-opus-5-6 claude-sonnet-5-6";
        for m in allowed.split(' ') {
            assert_eq!(hard_ban_reason(m), None, "{m}");
        }
        // Both validators ban the same models.
        let python = include_str!("../../../plugins/kojo-skills/scripts/kojo_config.py");
        assert!(python.contains(HARD_BANS));

        let banned =
            "gemini-3-pro Google/Gemini-3.5-Flash gemini3 gemini-2.5-pro gemini-2-5-flash \
            GEMINI-4-Hydrogen gemini-4-argon models/gemini_4_argon-preview fable claude-Fable-5";
        let routing = json!({"complexBackend": "a", "complexUi": "a", "deepDebugging": "a", "fastScoped": ["a"]});
        let maker = json!({"model": "a", "fallback": ["a"], "advisoryModel": "a", "subagentModels": ["a"],
            "routing": routing});
        for (m, field) in banned.split(' ').flat_map(|m| MODEL_FIELDS.map(|f| (m, f))) {
            let item = ["", "/0"][usize::from(maker.pointer(field).unwrap().is_array())];
            let mut cfg = crate::schema::starter();
            cfg["stations"] = json!({"maker": maker});
            let at = format!("/stations/maker{field}{item}");
            *cfg.pointer_mut(&at).unwrap() = m.into();
            let want = format!("${}", at.replace("/0", "[0]").replace('/', "."));
            // The schema keyword, then the second check behind it.
            for errs in [crate::config::validate_value(&cfg), check(&cfg)] {
                let paths: Vec<_> = errs.iter().map(|e| e.path.as_str()).collect();
                assert_eq!(paths, [want.as_str()], "{m}");
            }
        }
    }
}
