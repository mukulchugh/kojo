//! Self-contained station instructions for channels that cannot read the repo, and the
//! placeholder fill shared with routines.

use serde_json::Value;
#[cfg(test)]
use std::path::Path;

/// (station, instructions). Embedded so `kojo station print` works without the repo.
pub const STATIONS: [(&str, &str); 11] = [
    (
        "critic",
        include_str!("../../../stations/critic/INSTRUCTIONS.md"),
    ),
    (
        "desk",
        include_str!("../../../stations/desk/INSTRUCTIONS.md"),
    ),
    (
        "foreman",
        include_str!("../../../stations/foreman/INSTRUCTIONS.md"),
    ),
    (
        "inquiry",
        include_str!("../../../stations/inquiry/INSTRUCTIONS.md"),
    ),
    (
        "maker",
        include_str!("../../../stations/maker/INSTRUCTIONS.md"),
    ),
    (
        "recorder",
        include_str!("../../../stations/recorder/INSTRUCTIONS.md"),
    ),
    (
        "scribe",
        include_str!("../../../stations/scribe/INSTRUCTIONS.md"),
    ),
    (
        "sentinel",
        include_str!("../../../stations/sentinel/INSTRUCTIONS.md"),
    ),
    (
        "spec",
        include_str!("../../../stations/spec/INSTRUCTIONS.md"),
    ),
    (
        "watch",
        include_str!("../../../stations/watch/INSTRUCTIONS.md"),
    ),
    (
        "witness",
        include_str!("../../../stations/witness/INSTRUCTIONS.md"),
    ),
];

pub fn names() -> Vec<&'static str> {
    STATIONS.iter().map(|s| s.0).collect()
}

pub fn instructions(name: &str) -> Option<&'static str> {
    STATIONS.iter().find(|s| s.0 == name).map(|s| s.1)
}

/// Values for <OWNER>, <TEAM>, <BASE>, <REPO> from a kojo.json, when it has them.
pub fn placeholder_values(cfg: Option<&Value>) -> Vec<(&'static str, String)> {
    let Some(c) = cfg else { return vec![] };
    let mut v = Vec::new();
    let s = |p: &str| c.pointer(p).and_then(Value::as_str).map(String::from);
    if let Some(o) = s("/repo/ownerHandle").filter(|o| o != "your-handle") {
        v.push(("<OWNER>", o));
    }
    if let Some(t) = crate::config::team_key_of(
        c.pointer("/repo/issueKeyPattern")
            .and_then(Value::as_str)
            .unwrap_or(""),
    ) {
        v.push(("<TEAM>", t));
    }
    if let Some(b) = s("/repo/defaultBaseBranch") {
        v.push(("<BASE>", b));
    }
    if let Some(r) = s("/repo/name").filter(|r| r != "your-org/your-repo") {
        v.push(("<REPO>", r));
    }
    v
}

/// The instructions with placeholders filled from kojo.json where known.
pub fn print(name: &str, cfg: Option<&Value>) -> Option<String> {
    let mut t = instructions(name)?.to_string();
    for (k, val) in placeholder_values(cfg) {
        t = t.replace(k, &val);
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_station_has_a_self_contained_block() {
        assert_eq!(names().len(), 11);
        for (n, t) in STATIONS {
            assert!(t.starts_with("# Kojo station: "), "{n}");
            for must in [
                "## One responsibility",
                "## Must never",
                "## Never (every station)",
                "What did not run",
            ] {
                assert!(t.contains(must), "{n} lacks {must}");
            }
            let deny =
                crate::lint::deny_names(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")))
                    .expect("deny list");
            assert!(!deny.is_match(t), "{n} names a denied org or person");
            // Pastes as-is: no links into the repo, no repo doc paths, no org or vendor names.
            for bad in [
                "](",
                "stations/",
                "shared-template",
                "guardrails.md",
                "KOJO-RULES",
                "kojo-check.py",
                "Linear",
                "Slack",
                "\u{2014}",
            ] {
                assert!(!t.contains(bad), "{n} contains {bad}");
            }
        }
    }

    #[test]
    fn print_fills_placeholders_from_config() {
        let cfg = json!({"repo": {"name": "acme/app", "ownerHandle": "pat", "defaultBaseBranch": "develop", "issueKeyPattern": "^APP-[0-9]+$"}});
        let t = print("critic", Some(&cfg)).unwrap();
        assert!(
            t.contains("acme/app")
                && t.contains("APP-123")
                && t.contains("develop")
                && t.contains("pat")
        );
        assert!(!t.contains("<TEAM>") && !t.contains("<BASE>"));
        assert!(print("critic", None).unwrap().contains("<TEAM>"));
        assert!(print("nope", None).is_none());
    }
}
