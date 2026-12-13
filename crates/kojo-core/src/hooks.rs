//! Wires the two guard steps into a repo's agent runtimes: the before-command text check
//! (kojo guard) and the after-command check (kojo guard --post). Either alone leaves a gap: the
//! text check cannot see every writer, and the after check needs the before snapshot. Wiring only
//! adds entries; it never removes or rewrites one the owner wrote.

use serde_json::{json, Value};
use std::path::Path;

/// Tools both steps run on.
pub const MATCHER: &str = "Bash|Write|Edit|MultiEdit|NotebookEdit";
/// Before each tool call. "|| exit 2" fails closed when kojo is not on PATH.
pub const PRE: &str = "kojo guard || exit 2";
/// After each tool call.
pub const POST: &str = "kojo guard --post || exit 2";

const CLAUDE: &str = ".claude/settings.json";
const CURSOR: &str = ".cursor/hooks.json";

fn is_pre(cmd: &str) -> bool {
    (cmd.contains("kojo guard") || cmd.contains("kojo-guard")) && !cmd.contains("--post")
}
fn is_post(cmd: &str) -> bool {
    cmd.contains("kojo guard --post")
}

/// Every command string under hooks.<event>, in both the Claude shape (matcher groups with a
/// hooks list) and the Cursor shape (a flat list of {command}).
fn commands(v: &Value, event: &str) -> Vec<String> {
    let mut out = Vec::new();
    for e in v
        .pointer(&format!("/hooks/{event}"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(c) = e.get("command").and_then(Value::as_str) {
            out.push(c.to_string());
        }
        for h in e
            .get("hooks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(c) = h.get("command").and_then(Value::as_str) {
                out.push(c.to_string());
            }
        }
    }
    out
}

/// (before step wired, after step wired) for one runtime file.
fn wired(file: &str, v: &Value) -> (bool, bool) {
    let (pre_events, post_events): (&[&str], &[&str]) = if file == CURSOR {
        (
            &["beforeShellExecution"],
            &["afterShellExecution", "afterFileEdit"],
        )
    } else {
        (&["PreToolUse"], &["PostToolUse"])
    };
    let pre = pre_events
        .iter()
        .all(|e| commands(v, e).iter().any(|c| is_pre(c)));
    let post = post_events
        .iter()
        .all(|e| commands(v, e).iter().any(|c| is_post(c)));
    (pre, post)
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(path) {
        Err(_) => Ok(None),
        Ok(t) => serde_json::from_str::<Value>(&t)
            .map(Some)
            .map_err(|e| format!("{} is not valid JSON: {e}", path.display())),
    }
}

fn push_event(v: &mut Value, event: &str, entry: Value) {
    if !v["hooks"].is_object() {
        v["hooks"] = json!({});
    }
    if !v["hooks"][event].is_array() {
        v["hooks"][event] = json!([]);
    }
    if let Some(a) = v["hooks"][event].as_array_mut() {
        a.push(entry);
    }
}

/// Adds the missing steps to .claude/settings.json and .cursor/hooks.json. Returns the files
/// it changed. Existing entries are kept as they are.
pub fn wire(root: &Path) -> Result<Vec<String>, String> {
    let mut changed = Vec::new();
    for file in [CLAUDE, CURSOR] {
        let path = root.join(file);
        let mut v = read_json(&path)?.unwrap_or_else(|| json!({}));
        if !v.is_object() {
            return Err(format!(
                "{file} is not a JSON object; wire the hooks by hand"
            ));
        }
        let cursor = file == CURSOR;
        if cursor && v.get("version").is_none() {
            v["version"] = json!(1);
        }
        let before = v.clone();
        if cursor {
            if !commands(&v, "beforeShellExecution")
                .iter()
                .any(|c| is_pre(c))
            {
                push_event(
                    &mut v,
                    "beforeShellExecution",
                    json!({"command": PRE, "timeout": 10}),
                );
            }
            for e in ["afterShellExecution", "afterFileEdit"] {
                if !commands(&v, e).iter().any(|c| is_post(c)) {
                    push_event(&mut v, e, json!({"command": POST, "timeout": 30}));
                }
            }
        } else {
            if !commands(&v, "PreToolUse").iter().any(|c| is_pre(c)) {
                push_event(
                    &mut v,
                    "PreToolUse",
                    json!({"matcher": MATCHER, "hooks": [{"type": "command", "command": PRE}]}),
                );
            }
            if !commands(&v, "PostToolUse").iter().any(|c| is_post(c)) {
                push_event(
                    &mut v,
                    "PostToolUse",
                    json!({"matcher": MATCHER, "hooks": [{"type": "command", "command": POST}]}),
                );
            }
        }
        if v != before {
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)
                    .map_err(|e| format!("cannot create {}: {e}", d.display()))?;
            }
            let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n";
            std::fs::write(&path, text).map_err(|e| format!("cannot write {file}: {e}"))?;
            changed.push(file.to_string());
        }
    }
    Ok(changed)
}

/// Ok(summary) when at least one runtime file wires both steps and none wires the before step
/// without the after step; Err(why) otherwise.
pub fn check(root: &Path) -> Result<String, String> {
    let mut both = Vec::new();
    let mut half = Vec::new();
    for file in [CLAUDE, CURSOR] {
        let Some(v) = read_json(&root.join(file))? else {
            continue;
        };
        match wired(file, &v) {
            (true, true) => both.push(file),
            (false, false) => {}
            (true, false) => half.push(format!("{file} runs kojo guard but not kojo guard --post")),
            (false, true) => half.push(format!("{file} runs kojo guard --post but not kojo guard")),
        }
    }
    if !half.is_empty() {
        return Err(half.join("; "));
    }
    if both.is_empty() {
        return Err(format!("neither {CLAUDE} nor {CURSOR} runs kojo guard before and kojo guard --post after each tool call"));
    }
    Ok(format!(
        "before and after guard steps wired in {}",
        both.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_adds_both_steps_and_check_passes() {
        let d = tempfile::tempdir().unwrap();
        assert!(check(d.path()).is_err());
        let changed = wire(d.path()).unwrap();
        assert_eq!(changed.len(), 2);
        assert!(check(d.path()).is_ok());
        assert!(
            wire(d.path()).unwrap().is_empty(),
            "wiring twice changes nothing"
        );
        let c: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join(CURSOR)).unwrap()).unwrap();
        for e in [
            "beforeShellExecution",
            "afterShellExecution",
            "afterFileEdit",
        ] {
            assert!(!commands(&c, e).is_empty(), "{e}");
        }
    }

    #[test]
    fn before_step_without_after_step_fails() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        std::fs::write(
            d.path().join(CLAUDE),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"kojo guard"}]}]}}"#,
        )
        .unwrap();
        let e = check(d.path()).unwrap_err();
        assert!(e.contains("not kojo guard --post"), "{e}");
        wire(d.path()).unwrap();
        assert!(check(d.path()).is_ok());
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join(CLAUDE)).unwrap()).unwrap();
        assert_eq!(
            v["hooks"]["PreToolUse"].as_array().unwrap().len(),
            1,
            "the owner's entry is kept, not duplicated"
        );
    }
}
