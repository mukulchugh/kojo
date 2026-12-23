use kojo_core::adapters::CATALOG;
use kojo_core::config::validate_value;
use kojo_core::environment::{CleanupPolicy, ENVIRONMENT_ID_PATTERN};
use kojo_core::report::{Diag, Level};
use kojo_core::schema::{schema, starter};
use serde_json::{json, Value};

const ENVIRONMENT: &str = "/properties/adapters/properties/environment";

fn errors(cfg: &Value) -> Vec<Diag> {
    validate_value(cfg)
        .into_iter()
        .filter(|d| d.level == Level::Error)
        .collect()
}

fn with_environment(block: Value) -> Value {
    let mut cfg = starter();
    cfg["adapters"]["environment"] = block;
    cfg
}

fn custom(options: Value) -> Value {
    with_environment(json!({"kind": "custom", "command": "sandbox-bridge", "options": options}))
}

fn option_schema() -> &'static Value {
    schema()
        .pointer(&format!(
            "{ENVIRONMENT}/allOf/0/properties/options/properties"
        ))
        .unwrap()
}

#[test]
fn env_profiles_existing_files_still_valid() {
    assert_eq!(errors(&starter()), vec![]);
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut seen = 0;
    for dir in std::fs::read_dir(examples).unwrap() {
        let file = dir.unwrap().path().join("kojo.json");
        if file.is_file() {
            let cfg = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            assert_eq!(errors(&cfg), vec![], "{}", file.display());
            seen += 1;
        }
    }
    assert!(seen >= 2);
}

#[test]
fn environment_adapter_slot_validates() {
    let ok = custom(
        json!({"environmentId": "saved-env:1.a_b", "isolatePerRepo": true,
        "remote": true, "os": "linux", "repo": "owner/name"}),
    );
    assert_eq!(errors(&ok), vec![]);
    assert_eq!(errors(&with_environment(json!({"kind": "none"}))), vec![]);

    let long = "a".repeat(129);
    for id in ["has space", "-leading", "", long.as_str()] {
        let errs = errors(&custom(json!({"environmentId": id})));
        assert!(!errs.is_empty(), "{id:?}");
        assert!(errs.iter().all(|e| !e.fix.is_empty()), "{errs:?}");
    }
    let errs = errors(&with_environment(json!({"kind": "custom"})));
    assert!(errs.iter().any(|e| e.msg.contains("no command or webhook")));
    assert!(errs.iter().all(|e| !e.fix.is_empty()), "{errs:?}");
}

#[test]
fn environment_cleanup_policy_is_bounded_and_defaulted() {
    let defaults = serde_json::to_value(CleanupPolicy::default()).unwrap();
    for (field, value) in defaults.as_object().unwrap() {
        assert_eq!(&option_schema()[field]["default"], value, "{field}");
    }
    assert_eq!(
        option_schema()["environmentId"]["pattern"],
        json!(ENVIRONMENT_ID_PATTERN)
    );
    for (field, bad) in [
        ("idleTtlMinutes", json!(0)),
        ("maxDiskPercent", json!(100)),
        ("maxScratchDirs", json!(-1)),
        ("killGraceSeconds", json!("10")),
    ] {
        let errs = errors(&custom(json!({ field: bad })));
        assert!(!errs.is_empty(), "{field}");
    }
}

#[test]
fn new_config_names_no_runtime_or_vendor() {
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
    let new_text = [
        ENVIRONMENT,
        "/properties/connectors",
        "/properties/stationProfiles",
        "/$defs/connector",
        "/$defs/stationProfile",
    ]
    .map(|p| schema().pointer(p).unwrap().to_string())
    .join("\n")
        + include_str!("../src/environment.rs")
        + include_str!("../src/profiles.rs");
    let new_text = new_text.to_ascii_lowercase();
    let words: Vec<&str> = new_text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .collect();
    for spec in CATALOG.iter().filter(|s| !generic.contains(&s.kind)) {
        assert!(!words.contains(&spec.kind), "names {}", spec.kind);
    }
}
