//! The Rust ready gate and the Python one (kojo-check.py ready) must agree on when Sentinel
//! is required. Both read the same case table; the Python side is
//! plugins/kojo-skills/scripts/tests/test_kojo_check.py (test_ready_sentinel_parity_with_rust).

use kojo_core::gates::{ready, ReadyArgs, VendorRule};
use kojo_core::protocol::{GateVerdict, PrSnapshot};
use serde_json::{json, Value};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn verdict(station: &str, family: &str) -> GateVerdict {
    serde_json::from_value(
        json!({"gate": station, "sha": SHA, "status": "pass", "exitCode": 0,
        "actor": {"station": station, "session": format!("s-{station}"), "modelFamily": family}}),
    )
    .unwrap()
}

#[test]
fn sentinel_requirement_matches_the_python_gate() {
    let table = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../plugins/kojo-skills/scripts/tests/fixtures/ready-sentinel-parity.json"
    );
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(table).unwrap()).unwrap();
    assert!(!cases.is_empty());
    for c in &cases {
        let snap: PrSnapshot = serde_json::from_value(json!({"state": "open", "headSha": SHA,
            "baseBranch": "staging", "behindBy": 0, "mergeable": "clean",
            "checks": [{"name": "ci", "state": "pass"}], "unresolvedThreads": 0,
            "labels": c["labels"]}))
        .unwrap();
        let mut verdicts = vec![
            verdict("maker", "claude"),
            verdict("critic", "codex"),
            verdict("witness", "claude"),
        ];
        for with_sentinel in [false, true] {
            if with_sentinel {
                verdicts.push(verdict("sentinel", "codex"));
            }
            let a = ReadyArgs {
                sha: SHA,
                base: "staging",
                stop_label: "kojo:stop",
                critic_sha: None,
                witness_sha: None,
                sentinel_sha: None,
                flagged: c["flagged"].as_bool().unwrap(),
                verdicts: &verdicts,
                vendor: VendorRule::Required,
            };
            let r = ready(Ok(snap.clone()), &a);
            let blocked = r.lines.iter().any(|l| l.contains("Sentinel clear"));
            let want = c["sentinel"].as_bool().unwrap() && !with_sentinel;
            assert_eq!(
                blocked, want,
                "{c} sentinel verdict={with_sentinel}: {:?}",
                r.lines
            );
            assert_eq!(r.code, if want { 1 } else { 0 }, "{c}: {:?}", r.lines);
        }
    }
}
