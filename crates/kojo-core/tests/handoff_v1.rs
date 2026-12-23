//! The typed `kojo.handoff/v1` packet. One table of cases is read by this suite and by
//! packages/kojo-edge/tests/handoff-v1.test.ts, so both renderers agree byte for byte.

use kojo_core::protocol::{format_handoff, DecisionSource, HandoffV1, HandoffView, VerdictStatus};
use kojo_core::stations;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn table() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/handoff-v1.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn parse(v: &Value) -> Result<HandoffV1, Vec<String>> {
    HandoffV1::from_json(&v.to_string())
}

/// Sets the value at a JSON pointer, or removes it when `value` is None.
fn mutate(packet: &mut Value, at: &str, value: Option<&Value>) {
    let (parent, key) = at.rsplit_once('/').unwrap();
    let parent = packet.pointer_mut(parent).unwrap();
    match (parent, value) {
        (Value::Object(o), Some(v)) => {
            o.insert(key.into(), v.clone());
        }
        (Value::Object(o), None) => assert!(o.remove(key).is_some(), "{at} is not there"),
        (Value::Array(a), Some(v)) => a[key.parse::<usize>().unwrap()] = v.clone(),
        _ => panic!("cannot apply {at}"),
    }
}

#[test]
fn c1_round_trip() {
    let t = table();
    for name in ["valid", "empty"] {
        let p = parse(&t[name]).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), t[name], "{name}");
    }
    let p = parse(&t["valid"]).unwrap();
    assert_eq!(p.decisions[0].source, DecisionSource::Owner);
    assert_eq!(p.decisions[1].source, DecisionSource::Adr);
    assert_eq!(p.criteria[0].status, VerdictStatus::Pass);
    assert_eq!(p.criteria[2].status, VerdictStatus::Unknown);
}

#[test]
fn c3_rejects_invalid() {
    let t = table();
    let rows = t["invalid"].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        let mut v = t["valid"].clone();
        mutate(&mut v, row["at"].as_str().unwrap(), row.get("value"));
        let why = parse(&v).expect_err(&row.to_string()).join("; ");
        assert!(why.contains(row["token"].as_str().unwrap()), "{row}: {why}");
    }
    // Forms serde would otherwise accept, which the other language rejects.
    let mut v = t["valid"].clone();
    v["contextDigest"][0] = json!(["docs/plan.md", "c".repeat(40)]);
    assert!(parse(&v).is_err());
    let mut v = t["valid"].clone();
    v["criteria"][0]["status"] = json!({"pass": null});
    assert!(parse(&v).is_err());
    let twice = t["valid"]
        .to_string()
        .replacen('{', r#"{"why":"twice","#, 1);
    let why = HandoffV1::from_json(&twice).unwrap_err().join("; ");
    assert!(why.contains("duplicate field `why`"), "{why}");
}

#[test]
fn c5_render_golden() {
    let t = table();
    for name in ["valid", "empty"] {
        let p = parse(&t[name]).unwrap();
        assert_eq!(
            format_handoff(&p).unwrap(),
            t["render"][name].as_str().unwrap(),
            "{name}"
        );
    }
    let mut p = parse(&t["valid"]).unwrap();
    p.what_did_not_run = " ".into();
    assert!(
        format_handoff(&p).is_err(),
        "an unparsed packet is still checked"
    );
}

#[test]
fn c7_blind_view() {
    let t = table();
    let valid = parse(&t["valid"]).unwrap();
    for station in ["critic", "witness"] {
        let view = valid.view_for(station).unwrap();
        assert!(matches!(view, HandoffView::Blind(_)));
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            t["blind"],
            "{station}"
        );
    }

    let blind = t["blind"].as_object().unwrap();
    let valid_keys = t["valid"].as_object().unwrap().keys();
    let hidden: Vec<&String> = valid_keys.filter(|k| !blind.contains_key(*k)).collect();
    assert_eq!((blind.len(), hidden.len()), (13, 10));
    let mut marked = t["valid"].clone();
    for k in hidden {
        let mark = json!(format!("MARK-{k}"));
        let list = marked[k].is_array();
        marked[k] = if list { json!([mark]) } else { mark };
    }
    let marked = parse(&marked).unwrap();
    for station in ["critic", "witness"] {
        let view = serde_json::to_value(marked.view_for(station).unwrap()).unwrap();
        let keys = view.as_object().unwrap().keys();
        assert!(keys.eq(blind.keys()), "{station}: {view}");
        assert!(!view.to_string().contains("MARK-"), "{station}: {view}");
    }

    for station in stations::names() {
        if station != "critic" && station != "witness" {
            assert_eq!(
                valid.view_for(station).unwrap(),
                HandoffView::Full(Box::new(valid.clone())),
                "{station}"
            );
        }
    }
    for station in ["Critic", " witness", "reviewer", ""] {
        assert!(valid.view_for(station).is_err(), "{station:?}");
    }
    let mut invalid = valid.clone();
    invalid.head_sha = "abc".into();
    for station in stations::names() {
        assert!(invalid.view_for(station).is_err(), "{station}");
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[test]
fn c12_cites_git() {
    let t = table();
    for key in ["content", "body", "diff"] {
        for at in [format!("/{key}"), format!("/contextDigest/0/{key}")] {
            let mut v = t["valid"].clone();
            mutate(&mut v, &at, Some(&json!("file text")));
            let why = parse(&v).expect_err(&at).join("; ");
            assert!(
                why.contains(&format!("unknown field `{key}`")),
                "{at}: {why}"
            );
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let commit = |text: &str| {
        std::fs::write(dir.join("plan.md"), text).unwrap();
        git(dir, &["add", "plan.md"]);
        git(dir, &["commit", "-qm", "step"]);
        git(dir, &["rev-parse", "HEAD"])
    };
    git(dir, &["init", "-q"]);
    let base = commit("before\n");
    let blob = git(dir, &["rev-parse", "HEAD:plan.md"]);
    git(dir, &["checkout", "-qb", "work"]);
    let head = commit("after\n");

    let mut v = t["valid"].clone();
    v["baseSha"] = json!(base);
    v["headSha"] = json!(head);
    v["contextDigest"] = json!([{"path": "plan.md", "sha": blob}]);
    let p = parse(&v).unwrap();

    let merge_base = git(dir, &["merge-base", &p.base_sha, &p.head_sha]);
    let cited = &p.context_digest[0];
    let at = |rev: &str| git(dir, &["rev-parse", &format!("{rev}:{}", cited.path)]);
    assert_eq!(cited.sha, at(&merge_base));
    assert_ne!(cited.sha, at(&p.head_sha));
}
