//! Connectors and station access profiles (`connectors`, `stationProfiles`).
//!
//! Rule of Two: a run that writes code or writes outside never reads raw outside text.
//! Everything here fails closed: a name, slot, mode or profile that cannot be resolved is refused.

use crate::config;
use crate::report::Diag;
use crate::schema::shown;
use crate::stations;
use serde_json::{Map, Value};

/// Every connector slot and the modes it allows. The schema enum lists the same slots.
pub const SLOT_MODES: [(&str, &[&str]); 10] = [
    ("vcs", &["none", "read", "branch_write"]),
    ("tracker", &["none", "read", "card_write"]),
    ("comms_readonly", &["none", "read"]),
    ("transcripts_readonly", &["none", "read"]),
    ("email_readonly", &["none", "read"]),
    ("incidents", &["none", "read"]),
    ("observability", &["none", "read"]),
    ("product_data", &["none", "read"]),
    ("hosting", &["none", "read", "preview_read"]),
    ("queue_cache", &["none", "relay"]),
];
/// Slots that carry text written by people outside the repo. With `hosting` they are private.
const RAW_SLOTS: [&str; 6] = [
    "comms_readonly",
    "transcripts_readonly",
    "email_readonly",
    "incidents",
    "observability",
    "product_data",
];
const CODE_STATIONS: [&str; 3] = ["maker", "scribe", "foreman"];
/// Profile keys that are not stations.
const EXTRA_PROFILES: [&str; 2] = ["incident-manager", "customer-request"];
const RELAY_FIX: &str = "keep the queue or cache outside the sandbox and reach it through a relay";

fn known_slot(s: &str) -> Option<&'static str> {
    SLOT_MODES.iter().map(|m| m.0).find(|x| *x == s)
}

fn modes(slot: &str) -> &'static [&'static str] {
    SLOT_MODES.iter().find(|m| m.0 == slot).map_or(&[], |m| m.1)
}

/// The slot an access name stands for: the declared connector's slot, else the slot so named.
fn slot_of(cfg: &Value, name: &str) -> Option<&'static str> {
    match cfg.get("connectors").and_then(|c| c.get(name)) {
        Some(c) => c.get("slot").and_then(Value::as_str).and_then(known_slot),
        None => known_slot(name),
    }
}

/// A station, `<station>.<run>`, or one of [`EXTRA_PROFILES`].
fn profile_known(key: &str) -> bool {
    let (station, run) = key
        .split_once('.')
        .map_or((key, None), |(s, r)| (s, Some(r)));
    let run_ok = |r: &str| {
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
        r.len() <= 32 && r.starts_with(plain) && r.chars().all(|c| plain(c) || "_-".contains(c))
    };
    EXTRA_PROFILES.contains(&key)
        || (stations::names().contains(&station) && run.is_none_or(run_ok))
}

/// (name, mode) pairs of a profile, or None when the profile cannot be read.
fn access(profile: &Value) -> Option<Vec<(&str, &str)>> {
    match profile.as_object()?.get("access") {
        None => Some(Vec::new()),
        Some(a) => a
            .as_object()?
            .iter()
            .map(|(name, mode)| Some((name.as_str(), mode.as_str()?)))
            .collect(),
    }
}

/// A code-writing station (any run of it), or any profile with a `vcs` branch write or a
/// `tracker` card write.
fn writes_code_or_cards(cfg: &Value, profile: &str, access: &[(&str, &str)]) -> bool {
    CODE_STATIONS.contains(&profile.split('.').next().unwrap_or(profile))
        || access.iter().any(|(name, mode)| {
            let writes = |slot: &str| slot_of(cfg, name).is_none_or(|s| s == slot);
            (*mode == "branch_write" && writes("vcs"))
                || (*mode == "card_write" && writes("tracker"))
        })
}

/// A profile or connector entry that names any write outside the repo.
fn writes_outside(entry: Option<&Value>) -> bool {
    entry
        .and_then(|e| e.get("externalWrite"))
        .is_some_and(|w| w.as_array().is_none_or(|a| !a.is_empty()))
}

/// The mode a profile gives a connector: by its name, else by its slot.
fn grant<'a>(access: &[(&str, &'a str)], name: &str, slot: &str) -> Option<&'a str> {
    let find = |key: &str| access.iter().find(|a| a.0 == key).map(|a| a.1);
    find(name).or_else(|| find(slot))
}

/// An egress allow entry that opens more than the hosts of one domain. The only wildcard that
/// does not is a leading `*.` before a domain of two or more labels, as in `*.example.com`.
fn opens_egress(entry: &str) -> bool {
    let entry = entry.trim();
    let address = entry.split_once("://").map_or(entry, |(_, rest)| rest);
    let host = address.split(['/', ':']).next().unwrap_or(address);
    let host = host.trim_end_matches('.');
    let one_domain = |rest: &str| {
        let labels: Vec<&str> = rest.split('.').collect();
        labels.len() > 1 && labels.iter().all(|l| !l.is_empty() && !l.contains('*'))
    };
    // 0.0.0.0/0 and ::/0 are every address. A URL path that ends in /0 is not a range.
    let every_address = address.strip_suffix("/0").is_some_and(|ip| {
        ip.split('.').all(|n| n.parse::<u8>().is_ok())
            || ip
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok()
            || ip.parse::<std::net::SocketAddr>().is_ok()
    });
    every_address || (host.contains('*') && !host.strip_prefix("*.").is_some_and(one_domain))
}

/// One sandbox serves several repos.
fn shared_sandbox(cfg: &Value) -> bool {
    cfg.pointer("/adapters/environment/options/isolatePerRepo")
        .is_some_and(|v| !v.is_null() && v != &Value::Bool(true))
}

/// Why `profile` may not be bound to `connectors`, or None when it may.
pub fn bind_problem(cfg: &Value, profile: &str, connectors: &[String]) -> Option<String> {
    if let Some(d) = config::validate_value(cfg).iter().find(|d| d.is_error()) {
        return Some(format!(
            "kojo.json has errors, so nothing can be bound: {} {}",
            d.path, d.msg
        ));
    }
    let who = shown(profile);
    if !profile_known(profile) {
        return Some(format!("unknown profile {who}"));
    }
    let profiles = cfg.get("stationProfiles");
    let entry = profiles.and_then(|p| p.get(profile));
    if profiles.is_some() && entry.is_none() {
        return Some(format!(
            "{who} has no stationProfiles entry, so it is deny-all"
        ));
    }
    let acc = entry.and_then(access).unwrap_or_default();
    let mut writes = writes_code_or_cards(cfg, profile, &acc) || writes_outside(entry);
    let mut held = Vec::new();
    for name in connectors {
        let what = shown(name);
        let connector = cfg.get("connectors").and_then(|c| c.get(name));
        let (Some(c), Some(slot)) = (connector, slot_of(cfg, name)) else {
            return Some(format!("connector {what} is not declared"));
        };
        if slot == "queue_cache" {
            return Some(format!("{what} is a queue_cache: {RELAY_FIX}"));
        }
        // Without stationProfiles the connector's own mode is all there is to go on.
        let mode = match entry {
            Some(_) => grant(&acc, name, slot),
            None => c.get("mode").and_then(Value::as_str),
        };
        writes |= writes_outside(connector)
            || (slot == "vcs" && !matches!(mode, Some("read" | "none")))
            || (slot == "tracker" && mode == Some("card_write"));
        held.push((what, slot, mode));
    }
    let raw = held.iter().find(|h| RAW_SLOTS.contains(&h.1));
    if let Some((what, slot, _)) = raw {
        if writes {
            return Some(format!(
                "Rule of Two: {who} can write and may not hold {what} ({slot})"
            ));
        }
        if shared_sandbox(cfg) {
            return Some(format!(
                "{what} ({slot}) cannot enter a shared sandbox: set isolatePerRepo to true"
            ));
        }
    }
    let ungranted = held
        .iter()
        .find(|h| entry.is_some() && h.2.is_none_or(|m| m == "none"));
    ungranted.map(|(what, ..)| format!("{who} does not grant {what}"))
}

/// R6. Runs even when the schema fails: no mode may name a merge.
pub fn merge_modes(cfg: &Value) -> Vec<Diag> {
    fn scan(v: &Value, path: &str, errs: &mut Vec<Diag>) {
        match v {
            Value::String(s) if s.to_lowercase().contains("merge") => errs.push(Diag::error(
                path,
                format!("mode \"{}\" names a merge. Kojo never merges", shown(s)),
                format!("remove the merge mode from {path}"),
            )),
            Value::Array(a) => a.iter().for_each(|x| scan(x, path, errs)),
            Value::Object(o) => {
                for (k, x) in o {
                    scan(x, &format!("{path}.{}", shown(k)), errs);
                }
            }
            _ => {}
        }
    }
    let mut errs = Vec::new();
    for (block, field) in [("connectors", "mode"), ("stationProfiles", "access")] {
        let entries = cfg.get(block).and_then(Value::as_object);
        for (key, entry) in entries.into_iter().flatten() {
            if let Some(v) = entry.get(field) {
                scan(v, &format!("$.{block}.{}.{field}", shown(key)), &mut errs);
            }
        }
    }
    errs
}

/// Cross-field checks for `connectors` and `stationProfiles`.
pub fn check(cfg: &Value) -> Vec<Diag> {
    let mut errs = Vec::new();
    let empty = Map::new();
    let connectors = cfg
        .get("connectors")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut any_raw = false;
    for (name, c) in connectors {
        any_raw |= check_connector(cfg, name, c, &mut errs);
    }
    let Some(profiles) = cfg.get("stationProfiles") else {
        return errs;
    };
    let Some(profiles) = profiles.as_object() else {
        errs.push(Diag::error(
            "$.stationProfiles",
            "cannot be read",
            "make $.stationProfiles an object keyed by station",
        ));
        return errs;
    };
    for (key, profile) in profiles {
        any_raw |= check_profile(cfg, key, profile, &mut errs);
    }
    for station in stations::names() {
        let listed = |k: &String| profile_known(k) && k.split('.').next() == Some(station);
        if !profiles.keys().any(listed) {
            errs.push(Diag::warn(
                "$.stationProfiles",
                format!("{station} has no profile: it loads as deny-all"),
                format!("add $.stationProfiles.{station}, or leave it deny-all"),
            ));
        }
    }
    // Every station has a profile here, deny-all ones included, so code writers exist.
    if any_raw && shared_sandbox(cfg) {
        errs.push(Diag::error(
            "$.adapters.environment.options.isolatePerRepo",
            "cannot isolate code writers from raw outside text when repos share an environment",
            "set $.adapters.environment.options.isolatePerRepo to true",
        ));
    }
    errs
}

/// Returns whether the connector carries raw outside text.
fn check_connector(cfg: &Value, name: &str, c: &Value, errs: &mut Vec<Diag>) -> bool {
    let path = format!("$.connectors.{}", shown(name));
    let Some(slot) = slot_of(cfg, name) else {
        errs.push(Diag::error(
            &path,
            "unknown or missing slot",
            format!(
                "set {path}.slot to one of {}",
                SLOT_MODES.map(|m| m.0).join(", ")
            ),
        ));
        return false;
    };
    if let Some(named) = known_slot(name).filter(|n| *n != slot) {
        errs.push(Diag::error(
            &path,
            format!("named like the {named} slot but declares {slot}"),
            format!("rename {path}, or set its slot to {named}"),
        ));
    }
    let allowed = modes(slot);
    if c.get("mode")
        .is_some_and(|m| !m.as_str().is_some_and(|m| allowed.contains(&m)))
    {
        errs.push(Diag::error(
            format!("{path}.mode"),
            format!("mode is not allowed for {slot}"),
            format!("set {path}.mode to one of {}", allowed.join(", ")),
        ));
    }
    let mounted = c
        .get("mountedInSandbox")
        .is_some_and(|m| m != &Value::Bool(false));
    if slot == "queue_cache" && mounted {
        errs.push(Diag::error(
            &path,
            "a queue_cache connector is mounted in the sandbox",
            format!("set {path}.mountedInSandbox to false, {RELAY_FIX}"),
        ));
    }
    RAW_SLOTS.contains(&slot)
}

/// Returns whether the profile holds raw outside text.
fn check_profile(cfg: &Value, key: &str, profile: &Value, errs: &mut Vec<Diag>) -> bool {
    let who = shown(key);
    let path = format!("$.stationProfiles.{who}");
    if !profile_known(key) {
        errs.push(Diag::error(
            &path,
            format!("unknown profile \"{who}\""),
            format!(
                "rename it to one of {}, {} (a run is <station>.<run>)",
                stations::names().join(", "),
                EXTRA_PROFILES.join(", ")
            ),
        ));
        return false;
    }
    let Some(acc) = access(profile) else {
        errs.push(Diag::error(
            &path,
            "profile cannot be read",
            format!("give {path}.access string modes"),
        ));
        return false;
    };
    let (mut raw, mut private) = (Vec::new(), Vec::new());
    let mut outside = writes_outside(Some(profile));
    for (name, mode) in &acc {
        let what = shown(name);
        let at = format!("{path}.access.{what}");
        let Some(slot) = slot_of(cfg, name) else {
            errs.push(Diag::error(
                &at,
                format!("\"{what}\" is not a slot name or a declared connector"),
                format!("declare $.connectors.{what} with a slot, or remove it from {path}"),
            ));
            continue;
        };
        let allowed = modes(slot).join(", ");
        if slot == "queue_cache" && *mode != "none" {
            errs.push(Diag::error(
                &at,
                "no station profile may hold a queue_cache",
                format!("remove {what} from {path}.access (modes: {allowed}), {RELAY_FIX}"),
            ));
        } else if !modes(slot).contains(mode) {
            errs.push(Diag::error(
                &at,
                format!("mode \"{}\" is not allowed for {slot}", shown(mode)),
                format!("set {at} to one of {allowed}"),
            ));
        }
        if *mode == "none" {
            continue;
        }
        if RAW_SLOTS.contains(&slot) {
            raw.push(what.clone());
        }
        if RAW_SLOTS.contains(&slot) || slot == "hosting" {
            private.push(what);
        }
    }
    // A grant by slot name reaches every connector of that slot, external writes included.
    let connectors = cfg.get("connectors").and_then(Value::as_object);
    outside |= connectors.into_iter().flatten().any(|(name, c)| {
        let mode = slot_of(cfg, name).and_then(|slot| grant(&acc, name, slot));
        writes_outside(Some(c)) && mode.is_some_and(|m| m != "none")
    });
    if !raw.is_empty() && (outside || writes_code_or_cards(cfg, key, &acc)) {
        let names = raw.join(", ");
        errs.push(Diag::error(
            &path,
            format!("Rule of Two: {who} reads raw outside text ({names}) and can write"),
            format!("split into a read run and an act run: remove {names} from {path}.access and give that reading to a run that writes nothing"),
        ));
    }
    if profile.pointer("/egress/default").and_then(Value::as_str) == Some("open")
        && !private.is_empty()
    {
        let names = private.join(", ");
        errs.push(Diag::error(
            format!("{path}.egress"),
            format!("open egress with private data ({names})"),
            format!("split the web run from the private run: {who} gets open egress or {names}, not both"),
        ));
    }
    let allow = profile.pointer("/egress/allow").and_then(Value::as_array);
    let mut allow = allow.into_iter().flatten().filter_map(Value::as_str);
    if let Some(entry) = allow
        .find(|e| opens_egress(e))
        .filter(|_| !private.is_empty())
    {
        let (entry, names) = (shown(entry), private.join(", "));
        errs.push(Diag::error(
            format!("{path}.egress.allow"),
            format!("\"{entry}\" opens egress with private data ({names})"),
            format!("name the hosts {who} needs in {path}.egress.allow (*.example.com is fine)"),
        ));
    }
    !raw.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{schema, starter};
    use serde_json::json;

    fn config(profiles: Value) -> Value {
        json!({
            "connectors": {
                "code": {"slot": "vcs"},
                "board": {"slot": "tracker"},
                "chat": {"slot": "comms_readonly"},
                "mail": {"slot": "email_readonly"},
                "host": {"slot": "hosting"},
                "queue": {"slot": "queue_cache", "mountedInSandbox": false}
            },
            "stationProfiles": profiles
        })
    }

    fn errors(cfg: &Value) -> Vec<Diag> {
        check(cfg).into_iter().filter(Diag::is_error).collect()
    }

    fn paths(cfg: &Value) -> Vec<String> {
        errors(cfg).into_iter().map(|d| d.path).collect()
    }

    #[test]
    fn slot_names_match_the_schema() {
        let listed = &schema()["$defs"]["connector"]["properties"]["slot"]["enum"];
        assert_eq!(listed, &json!(SLOT_MODES.map(|m| m.0)));
    }

    #[test]
    fn r1_each_slot_takes_only_its_own_modes() {
        let table = [
            ("vcs", "none read branch_write"),
            ("tracker", "none read card_write"),
            ("comms_readonly", "none read"),
            ("transcripts_readonly", "none read"),
            ("email_readonly", "none read"),
            ("incidents", "none read"),
            ("observability", "none read"),
            ("product_data", "none read"),
            ("hosting", "none read preview_read"),
            ("queue_cache", "none relay"),
        ];
        for (slot, allowed) in table {
            for mode in "none read branch_write card_write preview_read relay write".split(' ') {
                let ok = allowed.split(' ').any(|m| m == mode);
                let entry = json!({"connectors": {"x": {"slot": slot, "mode": mode}}});
                let want: &[&str] = if ok { &[] } else { &["$.connectors.x.mode"] };
                assert_eq!(paths(&entry), want, "{slot} {mode}");

                // A profile may never hold a queue, so relay is a connector mode only.
                let ok = ok && (slot != "queue_cache" || mode == "none");
                let used = json!({"stationProfiles": {"sentinel": {"access": {slot: mode}}}});
                let errs = errors(&used);
                assert_eq!(errs.len(), usize::from(!ok), "{slot} {mode}: {errs:?}");
                for e in errs {
                    assert_eq!(e.path, format!("$.stationProfiles.sentinel.access.{slot}"));
                    assert!(e.fix.contains(&allowed.replace(' ', ", ")), "{e:?}");
                }
            }
        }
    }

    #[test]
    fn r2_raw_text_never_meets_a_write() {
        let refused = [
            ("maker", json!({"access": {"chat": "read"}})),
            ("maker.fix", json!({"access": {"incidents": "read"}})),
            (
                "scribe",
                json!({"access": {"mail": "read", "chat": "read"}}),
            ),
            ("foreman", json!({"access": {"product_data": "read"}})),
            (
                "sentinel",
                json!({"access": {"code": "branch_write", "chat": "read"}}),
            ),
            (
                "witness",
                json!({"access": {"vcs": "branch_write", "transcripts_readonly": "read"}}),
            ),
            (
                "desk",
                json!({"access": {"observability": "read"}, "externalWrite": ["reply"]}),
            ),
            (
                "watch",
                json!({"access": {"chat": "read", "board": "card_write"}}),
            ),
            (
                "inquiry",
                json!({"access": {"email_readonly": "read", "tracker": "card_write"}}),
            ),
            (
                "desk.send",
                json!({"access": {"chat": "read", "board": "read"}}),
            ),
            (
                "desk.slot",
                json!({"access": {"chat": "read", "tracker": "read"}}),
            ),
        ];
        for (key, profile) in refused {
            let mut c = config(json!({ key: profile }));
            if key.starts_with("desk.") {
                c["connectors"]["board"]["externalWrite"] = json!(["comment"]);
            }
            let errs = errors(&c);
            assert_eq!(errs.len(), 1, "{key}: {errs:?}");
            assert_eq!(errs[0].path, format!("$.stationProfiles.{key}"));
            assert!(errs[0].msg.contains("Rule of Two"));
            assert!(errs[0].fix.contains("split into a read run and an act run"));
        }
        for allowed in [
            json!({"sentinel": {"access": {"code": "read", "chat": "read"}, "externalWrite": []}}),
            json!({"maker": {"access": {"code": "branch_write", "chat": "none", "host": "read"}}}),
            json!({"desk": {"access": {"board": "card_write"}, "externalWrite": ["reply"]}}),
            json!({"desk": {"access": {"board": "read", "chat": "read"}}}),
        ] {
            assert_eq!(paths(&config(allowed)), Vec::<String>::new());
        }
    }

    #[test]
    fn r3_queue_cache_stays_outside_every_sandbox() {
        let mut mounted = config(json!({}));
        mounted["connectors"]["queue"]["mountedInSandbox"] = json!(true);
        let by_name = config(json!({"watch": {"access": {"queue": "relay"}}}));
        let by_slot = config(json!({"watch": {"access": {"queue_cache": "read"}}}));
        for c in [mounted, by_name, by_slot] {
            let errs = errors(&c);
            assert_eq!(errs.len(), 1, "{errs:?}");
            assert!(errs[0].fix.contains("relay"));
        }
        let unused = config(json!({"watch": {"access": {"queue": "none"}}}));
        assert!(errors(&unused).is_empty());
    }

    #[test]
    fn r4_open_egress_never_meets_private_data() {
        let run = |name: &str, mode: &str, egress: &str| {
            config(json!({"inquiry": {"access": {name: mode}, "egress": {"default": egress}}}))
        };
        for name in ["chat", "mail", "host", "incidents", "hosting"] {
            let errs = errors(&run(name, "read", "open"));
            assert_eq!(errs.len(), 1, "{name}: {errs:?}");
            assert_eq!(errs[0].path, "$.stationProfiles.inquiry.egress");
            assert!(errs[0]
                .fix
                .contains("split the web run from the private run"));
            assert!(errors(&run(name, "read", "deny")).is_empty(), "{name}");
            assert!(errors(&run(name, "none", "open")).is_empty(), "{name}");
        }
        for name in ["code", "board"] {
            assert!(errors(&run(name, "read", "open")).is_empty(), "{name}");
        }
    }

    #[test]
    fn r4_a_wildcard_allow_list_is_open_egress() {
        let run = |name: &str, egress: Value| {
            errors(&config(
                json!({"inquiry": {"access": {name: "read"}, "egress": egress}}),
            ))
        };
        for host in [
            "*",
            "**",
            "*.*",
            ".*",
            " * ",
            "*.com",
            "*.com.",
            "*..com",
            "*:443",
            "https://*",
            "https://*/v1",
            "*://*/*",
            "*example.com",
            "api.*.com",
            "0.0.0.0/0",
            "::/0",
            "[::]/0",
            "https://0.0.0.0/0",
        ] {
            for egress in [
                json!({"default": "deny", "allow": ["api.example.com", host]}),
                json!({"allow": [host]}),
            ] {
                let errs = run("chat", egress);
                assert_eq!(errs.len(), 1, "{host}: {errs:?}");
                assert_eq!(errs[0].path, "$.stationProfiles.inquiry.egress.allow");
            }
            assert!(run("code", json!({"allow": [host]})).is_empty(), "{host}");
        }
        let named = json!([
            "api.example.com",
            "*.example.com",
            "https://*.example.com:443/v1/*",
            "https://example.com/*",
            "10.0.0.0/8",
            "https://api.example.com/v/0",
            "api.example.com/0"
        ]);
        assert!(run("chat", json!({"default": "deny", "allow": named})).is_empty());
    }

    #[test]
    fn r5_unknown_profile_keys_are_refused() {
        for key in [
            "Maker",
            "maker.",
            "maker.a.b",
            "maker.Fix",
            "maker.-x",
            "nobody",
            "incident-manager.night",
            "",
        ] {
            let errs = errors(&config(json!({ key: {} })));
            assert_eq!(errs.len(), 1, "{key}: {errs:?}");
            assert!(errs[0].msg.contains(&format!("\"{key}\"")));
            for known in stations::names().into_iter().chain(EXTRA_PROFILES) {
                assert!(errs[0].fix.contains(known), "{known}");
            }
        }
        let good = json!({"maker.fix-1_a": {}, "incident-manager": {}, "customer-request": {}});
        assert!(errors(&config(good)).is_empty());
    }

    #[test]
    fn r5_every_missing_station_loads_deny_all() {
        let diags = check(&config(json!({"watch.signals": {}, "critic": {}})));
        let warned: Vec<&str> = diags
            .iter()
            .map(|d| {
                assert!(!d.is_error() && d.path == "$.stationProfiles", "{d:?}");
                assert!(d.msg.contains("deny-all"));
                d.msg.split(' ').next().unwrap()
            })
            .collect();
        let mut missing = stations::names();
        missing.retain(|s| !["watch", "critic"].contains(s));
        assert_eq!(warned, missing);
        // Solo mode: no stationProfiles block, nothing to warn about.
        assert_eq!(check(&starter()), vec![]);
        let solo = json!({"connectors": {"chat": {"slot": "comms_readonly"}}});
        assert_eq!(check(&solo), vec![]);
    }

    #[test]
    fn r6_no_mode_may_name_a_merge() {
        for (block, value, at) in [
            (
                "stationProfiles",
                json!({"maker": {"access": {"vcs": "merge"}}}),
                "$.stationProfiles.maker.access.vcs",
            ),
            (
                "connectors",
                json!({"code": {"slot": "vcs", "mode": "Auto-MERGE"}}),
                "$.connectors.code.mode",
            ),
            // These fail the schema, so only a check outside it can name the merge.
            (
                "stationProfiles",
                json!({"maker": {"access": {"vcs": ["merge"]}}}),
                "$.stationProfiles.maker.access.vcs",
            ),
            (
                "connectors",
                json!({"code": {"slot": "other", "mode": "merge"}}),
                "$.connectors.code.mode",
            ),
        ] {
            let mut c = starter();
            c[block] = value;
            let diags = crate::config::validate_value(&c);
            let hit = diags
                .iter()
                .find(|d| d.msg.contains("Kojo never merges") && d.path == at);
            assert!(
                hit.is_some_and(|d| d.is_error() && d.msg.to_lowercase().contains("merge")),
                "{diags:?}"
            );
        }
    }

    #[test]
    fn e2_undeclared_unreadable_or_misnamed_is_refused() {
        for bad in [
            json!({"witness": {"access": {"ghost": "read"}}}),
            json!({"witness": {"access": {"ghost": "none"}}}),
            json!({"witness": {"access": {"chat": null}}}),
            json!({"witness": "all"}),
        ] {
            assert_eq!(errors(&config(bad.clone())).len(), 1, "{bad}");
        }
        // A connector named like a slot cannot launder its real slot.
        let mut c = config(json!({"maker": {"access": {"vcs": "read"}}}));
        c["connectors"]["vcs"] = json!({"slot": "comms_readonly"});
        assert_eq!(paths(&c), ["$.connectors.vcs", "$.stationProfiles.maker"]);
    }

    #[test]
    fn e5_shared_environment_with_raw_text() {
        let mut c = config(json!({}));
        c["adapters"] = json!({"environment": {"options": {"isolatePerRepo": false}}});
        assert_eq!(paths(&c), ["$.adapters.environment.options.isolatePerRepo"]);
        assert!(errors(&c)[0].msg.contains("isolate"));
        let mut solo = c.clone();
        solo.as_object_mut().unwrap().remove("stationProfiles");
        let mut no_raw = c.clone();
        no_raw["connectors"] = json!({"code": {"slot": "vcs"}});
        let mut bare = no_raw.clone();
        bare["stationProfiles"] = json!({"watch": {"access": {"incidents": "read"}}});
        assert_eq!(errors(&bare).len(), 1);
        c["adapters"]["environment"]["options"]["isolatePerRepo"] = json!(true);
        for ok in [solo, no_raw, c] {
            assert!(errors(&ok).is_empty(), "{ok}");
        }
    }

    #[test]
    fn secrets_in_the_new_blocks_are_refused() {
        let secret = format!("{}_{}", "ghp", "a1B2".repeat(6));
        for (pointer, value) in [
            (
                "/adapters/environment",
                json!({"kind": "custom", "command": "bridge", "options": {"environmentId": secret}}),
            ),
            (
                "/connectors",
                json!({"x": {"slot": "vcs", "scope": [secret]}}),
            ),
            (
                "/stationProfiles",
                json!({"watch": {"access": {"vcs": secret}}}),
            ),
            (
                "/stationProfiles",
                json!({ secret.as_str(): {"access": {}} }),
            ),
        ] {
            let mut c = starter();
            c["connectors"] = json!({});
            c["stationProfiles"] = json!({});
            c["adapters"]["environment"] = json!({"kind": "none"});
            *c.pointer_mut(pointer).unwrap() = value;
            let diags = crate::config::validate_value(&c);
            assert!(
                diags.iter().any(|d| d.msg.contains("looks like a secret")),
                "{pointer}: {diags:?}"
            );
            assert!(!format!("{diags:?}").contains(&secret), "{pointer} leaks");
        }
    }
}
