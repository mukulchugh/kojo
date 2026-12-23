//! The `stations` block in kojo.json.

use kojo_core::adapters::CATALOG;
use kojo_core::config::validate_value;
use kojo_core::schema::{schema, starter};
use kojo_core::stations;
use serde_json::{json, Value};

fn with(block: &str, value: Value) -> Value {
    let mut c = starter();
    c[block] = value;
    c
}

fn has_closed_values(v: &Value) -> bool {
    match v {
        Value::Object(o) => {
            o.contains_key("enum") || o.contains_key("const") || o.values().any(has_closed_values)
        }
        Value::Array(a) => a.iter().any(has_closed_values),
        _ => false,
    }
}

#[test]
fn stations_model_slots_valid_and_opaque() {
    let entry = json!({
        "runtime": "runner-a", "model": "Any Text/v9:beta", "fallback": ["b", "c", "d"],
        "modelFamily": "family-x", "modelParams": {"effort": "high", "limit": 8, "stream": true},
        "bannedModels": ["*-mini"], "remoteOnly": true, "advisoryModel": "e",
        "singleSession": false, "subagentModels": ["f", "g"]
    });
    let mut all = json!({ "defaults": entry });
    for name in stations::names() {
        all[name] = entry.clone();
    }
    assert_eq!(validate_value(&with("stations", all.clone())), vec![]);

    let props = &schema()["$defs"]["stationModel"]["properties"];
    for field in [
        "runtime",
        "model",
        "fallback",
        "modelFamily",
        "advisoryModel",
        "subagentModels",
    ] {
        assert!(props[field].is_object(), "{field}");
        assert!(
            !has_closed_values(&props[field]),
            "{field} is a closed list"
        );
    }
    let listed = schema()["properties"]["stations"]["properties"]
        .as_object()
        .unwrap();
    assert_eq!(listed.len(), stations::names().len() + 1);
    assert!(stations::names().iter().all(|n| listed.contains_key(*n)));
    for bad in [
        json!({"nobody": {}}),
        json!({"maker": {"fallback": ["a", "b", "c", "d"]}}),
        json!({"maker": {"modelParams": {"a": []}}}),
    ] {
        let errs = validate_value(&with("stations", bad.clone()));
        assert!(errs.iter().any(|e| e.is_error()), "{bad}");
    }
}

#[test]
fn stations_banned_model_every_field() {
    let paths = |all: Value| -> Vec<String> {
        validate_value(&with("stations", all))
            .into_iter()
            .map(|e| {
                assert!(e.is_error() && !e.fix.is_empty(), "{e:?}");
                e.path
            })
            .collect()
    };
    for (field, value, at) in [
        ("model", json!("Big-Mini"), "model"),
        ("fallback", json!(["ok", "a/b-mini"]), "fallback[1]"),
        ("advisoryModel", json!("x-MINI"), "advisoryModel"),
        ("subagentModels", json!(["x-mini"]), "subagentModels[0]"),
    ] {
        // Own field with own ban, own field with the default ban, default field with own ban.
        let own = json!({"maker": {field: value, "bannedModels": ["*-mini"]}});
        let banned_by_default =
            json!({"defaults": {"bannedModels": ["*-mini"]}, "maker": {field: value}});
        for all in [own, banned_by_default] {
            assert_eq!(paths(all), [format!("$.stations.maker.{at}")], "{field}");
        }
        let inherited = json!({"defaults": {field: value}, "maker": {"bannedModels": ["*-mini"]}});
        assert_eq!(paths(inherited), [format!("$.stations.defaults.{at}")]);
    }
    // defaults alone is checked, once, however many stations inherit it.
    let shared = json!({"defaults": {"model": "a-mini", "bannedModels": ["*-mini"]},
        "maker": {}, "critic": {}});
    assert_eq!(paths(shared), ["$.stations.defaults.model"]);
    // A station's own value replaces the default one, and its bans stay its own.
    let replaced = json!({"defaults": {"model": "a-mini"},
        "maker": {"model": "large", "bannedModels": ["*-mini"]}, "critic": {}});
    assert_eq!(paths(replaced), Vec::<String>::new());
    assert_eq!(
        paths(json!({"maker": {"bannedModels": ["!x"]}})),
        ["$.stations.maker.bannedModels[0]"]
    );
}

#[test]
fn stations_refuse_secret_model_params() {
    let secret = format!("{}_{}", "ghp", "a1B2".repeat(6));
    let cfg = with(
        "stations",
        json!({"maker": {"modelParams": {"note": secret}}}),
    );
    let diags = validate_value(&cfg);
    assert!(diags.iter().any(|d| d.msg.contains("looks like a secret")));
    assert!(!format!("{diags:?}").contains(&secret));
}

#[test]
fn stations_name_no_runtime_or_vendor() {
    // Catalog kinds that are plain words rather than product names.
    let generic = [
        "none",
        "custom",
        "manual",
        "local",
        "git",
        "webhook",
        "url-template",
    ];
    let new_text = ["/properties/stations", "/$defs/stationModel"]
        .map(|p| schema().pointer(p).unwrap().to_string())
        .join("\n")
        + include_str!("../src/station_models.rs");
    let new_text = new_text.to_ascii_lowercase();
    let words: Vec<&str> = new_text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .collect();
    for spec in CATALOG.iter().filter(|s| !generic.contains(&s.kind)) {
        assert!(!words.contains(&spec.kind), "names {}", spec.kind);
    }
}
