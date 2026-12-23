//! `connectors` and `stationProfiles` in kojo.json: fixtures, deny-all and environment binding.

use std::time::Duration;

use kojo_core::config::{self, validate_value};
use kojo_core::environment::{self, Op, Request};
use kojo_core::schema::starter;
use kojo_core::{profiles, stations};
use serde_json::{json, Value};

#[test]
fn env_profiles_code_writer_fail_closed() {
    let mut cfg = starter();
    cfg["connectors"] = json!({"code": {"slot": "vcs"}});
    cfg["stationProfiles"] = json!({"critic": {}});
    let diags = validate_value(&cfg);
    assert_eq!(diags.len(), stations::names().len() - 1, "{diags:?}");
    assert!(diags
        .iter()
        .all(|d| !d.is_error() && d.msg.contains("deny-all")));
    for station in ["maker", "scribe", "foreman"] {
        assert!(diags.iter().any(|d| d.msg.starts_with(station)));
        assert!(profiles::bind_problem(&cfg, station, &["code".into()]).is_some());
    }
    cfg["stationProfiles"] = json!({"maker": {"access": {"ghost": "read"}}});
    assert!(validate_value(&cfg)
        .iter()
        .any(|e| e.is_error() && e.msg.contains("ghost")));
}

#[test]
fn environment_bind_connectors_rule_of_two() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("adapter-ran");
    let command = format!(
        r#"touch '{}'; echo '{{"ok":true,"environmentId":"env-1"}}'"#,
        marker.display()
    );
    let mut solo = starter();
    solo["adapters"]["environment"] = json!({"kind": "custom", "command": command});
    solo["connectors"] = json!({
        "code": {"slot": "vcs", "mode": "branch_write"},
        "board": {"slot": "tracker"},
        "chat": {"slot": "comms_readonly"},
        "queue": {"slot": "queue_cache"}
    });
    let mut cfg = solo.clone();
    cfg["stationProfiles"] = json!({
        "maker": {"access": {"code": "branch_write", "board": "card_write"}},
        "watch.signals": {"access": {"comms_readonly": "read"}},
        "inquiry": {"access": {"chat": "none", "comms_readonly": "read"}},
        "sentinel": {}
    });
    // Without stationProfiles, only the connector's own mode says it writes cards.
    let mut cards = solo.clone();
    cards["connectors"]["board"]["mode"] = json!("card_write");
    cards["connectors"]["mail"] = json!({"slot": "email_readonly", "mode": "read"});
    let mut desk = cards.clone();
    desk["stationProfiles"] =
        json!({"desk": {"access": {"email_readonly": "read", "tracker": "card_write"}}});
    let mut shared = solo.clone();
    shared["adapters"]["environment"]["options"] = json!({"isolatePerRepo": false});
    let mut broken = cfg.clone();
    broken["repo"]["allowAutoMerge"] = json!(true);

    let bind = |cfg: &Value, op: Op, profile: &str, names: &[&str]| {
        let mut req = Request::new(cfg, op, "owner/name", profile);
        req.connectors = names.iter().map(|n| n.to_string()).collect();
        let _ = std::fs::remove_file(&marker);
        let out = environment::call(cfg, &req, Duration::from_secs(30));
        (out, marker.exists())
    };
    for (cfg, profile, names, why) in [
        (&cfg, "maker", &["chat"][..], "Rule of Two"),
        (&cfg, "maker", &["code", "chat"], "Rule of Two"),
        (&solo, "maker", &["chat"], "Rule of Two"),
        (&solo, "maker.fix", &["chat"], "Rule of Two"),
        (&solo, "sentinel", &["code", "chat"], "Rule of Two"),
        (&cards, "watch", &["chat", "board"], "Rule of Two"),
        (&cards, "watch", &["board", "mail"], "Rule of Two"),
        (&desk, "desk", &["mail", "board"], "Rule of Two"),
        (&desk, "desk", &["mail"], "Rule of Two"),
        (&cfg, "maker.fix", &["code"], "deny-all"),
        (&cfg, "desk", &[], "deny-all"),
        (&cfg, "maker.a.b", &["code"], "unknown profile"),
        (&solo, "Maker", &["code"], "unknown profile"),
        (&cfg, "maker", &["ghost"], "not declared"),
        (&cfg, "maker", &["vcs"], "not declared"),
        (&solo, "watch", &["queue"], "relay"),
        (&cfg, "watch.signals", &["board"], "does not grant"),
        (&cfg, "sentinel", &["code"], "does not grant"),
        (&cfg, "inquiry", &["chat"], "does not grant"),
        (&shared, "watch", &["chat"], "shared sandbox"),
        (&broken, "maker", &["code"], "kojo.json has errors"),
    ] {
        let (out, ran) = bind(cfg, Op::BindConnectors, profile, names);
        let err = out.expect_err(why);
        assert!(err.contains(why), "{profile} {names:?}: {err}");
        assert!(!ran, "the adapter ran for {profile} {names:?}");
    }
    let (out, ran) = bind(&cfg, Op::Create, "maker", &["code"]);
    assert!(out.is_err() && !ran, "only bindConnectors carries them");

    for (cfg, profile, names) in [
        (&cfg, "maker", &["code", "board"][..]),
        (&cfg, "watch.signals", &["chat"]),
        (&solo, "watch", &["chat", "board"]),
        (&solo, "maker", &["code"]),
        (&cards, "watch", &["board"]),
    ] {
        let (out, ran) = bind(cfg, Op::BindConnectors, profile, names);
        assert!(out.is_ok() && ran, "{profile} {names:?}: {out:?}");
    }
}

#[test]
fn env_profiles_fixtures() {
    for (file, code, needle) in [
        ("ok-full", 0, ""),
        ("e1-maker-raw-text", 1, "Rule of Two"),
        ("e1-writer-branch-write-raw-text", 1, "Rule of Two"),
        ("e4-queue-in-sandbox", 1, "relay"),
        ("e5-shared-environment", 1, "isolate"),
        ("secret-in-environment-id", 1, "looks like a secret"),
    ] {
        let path = format!(
            "{}/tests/fixtures/env-profiles/{file}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let report = config::run(path.as_ref(), None, false);
        let text = report.text();
        assert_eq!(report.code, code, "{file}: {text}");
        assert!(text.contains(needle), "{file}: {text}");
        assert_eq!(report.fixes().is_empty(), code == 0, "{file}: {text}");
        if file.starts_with("e1-") {
            assert_eq!(report.fixes().len(), 1, "{file}: {text}");
        }
        assert_eq!(text.contains("ERROR"), code == 1, "{file}: {text}");
    }
}
