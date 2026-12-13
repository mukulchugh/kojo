//! Hash-pinned skill installer for any runtime.
//!
//! 1. verifies `skills.lock.json` against every skill folder (exit 4 on drift)
//! 2. reads `harness/<name>.yaml` when the plugin ships one, else installs plain portable copies
//! 3. copies each skill and adds only the controls that harness file declares
//! 4. writes `<target>/.kojo-installed.json`
//!
//! Never runs a script from a skill. Refuses to overwrite a folder it did not install (exit 5).

use crate::adapters::{self, Slot};
use crate::report::Report;
use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const EXIT_DRIFT: i32 = 4;
pub const EXIT_FOREIGN: i32 = 5;

/// Harness names the installer accepts. Runtime catalog kinds also work (for example claude-code).
pub const HARNESSES: [&str; 6] = ["claude", "codex", "grok", "cursor", "pi", "custom"];

/// A skills plugin folder: `skills/`, `skills.lock.json`, optional `harness/*.yaml`.
#[derive(Debug, Clone)]
pub struct Plugin {
    pub root: PathBuf,
}

impl Plugin {
    pub fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }
    pub fn lock_path(&self) -> PathBuf {
        self.root.join("skills.lock.json")
    }
}

/// Find the plugin: `KOJO_PLUGIN_DIR`, else walk up from `start` looking for
/// `plugins/kojo-skills/skills.lock.json` or a folder holding `skills.lock.json` and `skills/`.
pub fn find_plugin(start: &Path) -> Option<Plugin> {
    if let Some(d) = std::env::var_os("KOJO_PLUGIN_DIR") {
        return Some(Plugin {
            root: PathBuf::from(d),
        });
    }
    for dir in start.ancestors() {
        let nested = dir.join("plugins").join("kojo-skills");
        if nested.join("skills.lock.json").is_file() {
            return Some(Plugin { root: nested });
        }
        if dir.join("skills.lock.json").is_file() && dir.join("skills").is_dir() {
            return Some(Plugin {
                root: dir.to_path_buf(),
            });
        }
    }
    None
}

fn skip(name: &str) -> bool {
    name == "__pycache__" || name == ".git" || name.ends_with(".pyc")
}

/// SHA-256 over sorted `relpath NUL sha256(bytes)` lines (caches ignored). Returns (hex, files).
pub fn dir_hash(path: &Path) -> (String, usize) {
    let mut files: Vec<(String, PathBuf)> = walkdir::WalkDir::new(path)
        .into_iter()
        .filter_entry(|e| !skip(&e.file_name().to_string_lossy()))
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            e.path().strip_prefix(path).ok().map(|r| {
                (
                    r.to_string_lossy().replace('\\', "/"),
                    e.path().to_path_buf(),
                )
            })
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut h = Sha256::new();
    for (rel, p) in &files {
        let bytes = std::fs::read(p).unwrap_or_default();
        h.update(format!("{rel}\0{}\n", hex::encode(Sha256::digest(&bytes))).as_bytes());
    }
    (hex::encode(h.finalize()), files.len())
}

/// Skill folder names (those holding SKILL.md), sorted.
pub fn skill_names(skills: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(skills)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().join("SKILL.md").is_file())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// `metadata.version` from a SKILL.md frontmatter.
pub fn skill_version(skills: &Path, name: &str) -> String {
    let text = std::fs::read_to_string(skills.join(name).join("SKILL.md")).unwrap_or_default();
    let re = Regex::new(r#"(?m)^\s+version:\s*"?([0-9.]+)"?\s*$"#).expect("static regex");
    re.captures(&text)
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| "0.0.0".into())
}

/// Every mismatch between the lock and the skills folder. Empty means pinned exactly.
pub fn verify_lock(p: &Plugin) -> Vec<String> {
    let lock: Value = match std::fs::read_to_string(p.lock_path())
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(v) => v,
        Err(e) => return vec![format!("skills.lock.json unreadable: {e}")],
    };
    let Some(pinned) = lock
        .get("skills")
        .and_then(Value::as_object)
        .filter(|_| lock["schema"] == 1 && lock["algorithm"] == "sha256")
    else {
        return vec![
            "skills.lock.json must have schema 1, algorithm sha256 and a skills map".into(),
        ];
    };
    let skills = p.skills_dir();
    let have = skill_names(&skills);
    let mut probs = Vec::new();
    for n in &have {
        if !pinned.contains_key(n) {
            probs.push(format!("skill {n} is not pinned in skills.lock.json"));
        }
    }
    for n in pinned.keys() {
        if !have.contains(n) {
            probs.push(format!("skills.lock.json pins missing skill {n}"));
        }
    }
    let hex64 = Regex::new("^[0-9a-f]{64}$").expect("static regex");
    for n in have.iter().filter(|n| pinned.contains_key(*n)) {
        let e = &pinned[n];
        let want = e.get("sha256").and_then(Value::as_str).unwrap_or("");
        if !hex64.is_match(want) {
            probs.push(format!("{n}: sha256 is not 64 hex chars"));
            continue;
        }
        let (digest, count) = dir_hash(&skills.join(n));
        if digest != want || Some(count as u64) != e.get("files").and_then(Value::as_u64) {
            probs.push(format!("{n}: folder hash does not match skills.lock.json"));
        }
        if e.get("version").and_then(Value::as_str) != Some(skill_version(&skills, n).as_str()) {
            probs.push(format!("{n}: version differs from SKILL.md metadata"));
        }
    }
    probs
}

fn scalar(v: &str) -> Value {
    let v = v.trim();
    if v.starts_with('[') && v.ends_with(']') {
        return Value::Array(
            v[1..v.len() - 1]
                .split(',')
                .filter(|x| !x.trim().is_empty())
                .map(scalar)
                .collect(),
        );
    }
    match v {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    let b = v.as_bytes();
    if b.len() >= 2 && b[0] == b[b.len() - 1] && (b[0] == b'"' || b[0] == b'\'') {
        return Value::String(v[1..v.len() - 1].to_string());
    }
    Value::String(v.to_string())
}

/// The small YAML subset harness files use: nested maps by indent, scalars, inline lists.
pub fn load_yaml(text: &str) -> Result<Value, String> {
    let key = Regex::new(r"^([A-Za-z0-9_.-]+):\s*(.*)$").expect("static regex");
    let mut root = Map::new();
    // Stack of (indent, path of keys from root).
    let mut stack: Vec<(i64, Vec<String>)> = vec![(-1, vec![])];
    for raw in text.lines() {
        let line = if raw.trim_start().starts_with('#') {
            ""
        } else {
            raw.split(" #").next().unwrap_or("").trim_end()
        };
        if line.trim().is_empty() {
            continue;
        }
        let ind = (line.len() - line.trim_start().len()) as i64;
        let c = key
            .captures(line.trim())
            .ok_or_else(|| format!("unparseable line {raw:?}"))?;
        while stack.last().is_some_and(|(i, _)| *i >= ind) {
            stack.pop();
        }
        let parent_path = stack.last().map(|(_, p)| p.clone()).unwrap_or_default();
        let mut node = &mut root;
        for k in &parent_path {
            node = node
                .get_mut(k)
                .and_then(Value::as_object_mut)
                .ok_or("bad nesting")?;
        }
        if c[2].is_empty() {
            node.insert(c[1].to_string(), Value::Object(Map::new()));
            let mut p = parent_path.clone();
            p.push(c[1].to_string());
            stack.push((ind, p));
        } else {
            node.insert(c[1].to_string(), scalar(&c[2]));
        }
    }
    Ok(Value::Object(root))
}

fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(h)) => PathBuf::from(h).join(rest),
        _ => PathBuf::from(p),
    }
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    for e in walkdir::WalkDir::new(src)
        .into_iter()
        .filter_entry(|e| !skip(&e.file_name().to_string_lossy()))
        .flatten()
    {
        let rel = e.path().strip_prefix(src).unwrap_or(Path::new(""));
        let to = dst.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&to)?;
        } else if e.file_type().is_file() {
            std::fs::copy(e.path(), &to)?;
        }
    }
    Ok(())
}

fn yaml_scalar(v: &Value) -> String {
    match v {
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(yaml_scalar).collect::<Vec<_>>().join(", ")
        ),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Add one skill's harness controls to its installed copy. The shape is chosen by which
/// controls the harness file declares, never by a vendor name.
fn apply_controls(dest: &Path, ctl: &Map<String, Value>) -> std::io::Result<()> {
    let b = |k: &str| ctl.get(k).and_then(Value::as_bool).unwrap_or(false);
    if let Some(tools) = ctl.get("allowed-tools").and_then(Value::as_array) {
        let p = dest.join("SKILL.md");
        let text = std::fs::read_to_string(&p)?;
        let tools: Vec<&str> = tools.iter().filter_map(Value::as_str).collect();
        let mut extra = format!(
            "allowed-tools: {}\ndisable-model-invocation: {}\n",
            tools.join(" "),
            b("disable-model-invocation")
        );
        if ctl.get("context").and_then(Value::as_str) == Some("fork") {
            extra.push_str("context: fork\n");
        }
        let end = text
            .get(4..)
            .and_then(|t| t.find("\n---\n"))
            .map(|i| i + 4)
            .ok_or_else(|| std::io::Error::other("SKILL.md has no frontmatter end"))?;
        std::fs::write(
            &p,
            format!("{}{extra}{}", &text[..end + 1], &text[end + 1..]),
        )
    } else if ctl.contains_key("allow_implicit_invocation") {
        std::fs::create_dir_all(dest.join("agents"))?;
        let sandbox = ctl
            .get("sandbox")
            .map(yaml_scalar)
            .unwrap_or_else(|| "read-only".into());
        std::fs::write(
            dest.join("agents").join("openai.yaml"),
            format!(
                "policy:\n  allow_implicit_invocation: {}\n  sandbox: {sandbox}\n",
                b("allow_implicit_invocation")
            ),
        )
    } else {
        let body: String = ctl
            .iter()
            .filter(|(k, _)| k.as_str() != "menus")
            .map(|(k, v)| format!("{k}: {}\n", yaml_scalar(v)))
            .collect();
        std::fs::write(dest.join("kojo-harness.yaml"), body)
    }
}

/// Default install folder for a harness without a harness file.
fn default_target(harness: &str) -> Option<String> {
    let kind = if harness == "claude" {
        "claude-code"
    } else {
        harness
    };
    adapters::find(Slot::Runtime, kind)
        .and_then(|s| s.skills_target)
        .map(String::from)
}

/// Install pinned skills for one harness into `target` (or the harness default).
pub fn install(p: &Plugin, harness: &str, target: Option<&Path>, dry: bool) -> Report {
    let mut r = Report::new();
    let probs = verify_lock(p);
    if !probs.is_empty() {
        for x in &probs {
            r.out(format!("DRIFT {x}"));
        }
        r.fix("review the skill change, then the owner re-pins skills.lock.json in a reviewed PR");
        return r.done(EXIT_DRIFT);
    }
    let lock: Value =
        serde_json::from_str(&std::fs::read_to_string(p.lock_path()).unwrap_or_default())
            .unwrap_or(Value::Null);
    let hfile = p.root.join("harness").join(format!("{harness}.yaml"));
    let hcfg = if hfile.is_file() {
        match std::fs::read_to_string(&hfile)
            .map_err(|e| e.to_string())
            .and_then(|t| load_yaml(&t))
        {
            Ok(v) => Some(v),
            Err(e) => {
                r.out(format!("STOP  {}: {e}", hfile.display()));
                r.fix(format!(
                    "fix {} (nested maps, scalars and inline lists only)",
                    hfile.display()
                ));
                return r.done(2);
            }
        }
    } else {
        None
    };
    let controls: Vec<(String, Map<String, Value>)> = match hcfg
        .as_ref()
        .and_then(|h| h.get("skills"))
        .and_then(Value::as_object)
    {
        Some(m) => m
            .iter()
            .map(|(k, v)| (k.clone(), v.as_object().cloned().unwrap_or_default()))
            .collect(),
        None => skill_names(&p.skills_dir())
            .into_iter()
            .map(|n| (n, Map::new()))
            .collect(),
    };
    let tgt = match target {
        Some(t) => t.to_path_buf(),
        None => match hcfg
            .as_ref()
            .and_then(|h| h.get("install_target"))
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| default_target(harness))
        {
            Some(t) => expand_home(&t),
            None => {
                r.out(format!(
                    "STOP  no default install folder for harness {harness}"
                ));
                r.fix(format!(
                    "rerun with --target <skills folder your {harness} runtime reads>"
                ));
                return r.done(2);
            }
        },
    };
    let manifest = tgt.join(".kojo-installed.json");
    let owned: Vec<String> = std::fs::read_to_string(&manifest)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| {
            v.get("skills")
                .and_then(Value::as_object)
                .map(|m| m.keys().cloned().collect())
        })
        .unwrap_or_default();
    for (n, _) in &controls {
        let dest = tgt.join(n);
        if dest.exists() && !owned.contains(n) {
            r.out(format!(
                "STOP  {} exists and was not installed by Kojo",
                dest.display()
            ));
            r.fix(format!(
                "move or rename {} yourself, then rerun",
                dest.display()
            ));
            return r.done(EXIT_FOREIGN);
        }
    }
    if dry {
        for (n, _) in &controls {
            r.out(format!("would install {n} -> {}", tgt.join(n).display()));
        }
        return r.done(0);
    }
    let res = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&tgt)?;
        for (n, ctl) in &controls {
            let dest = tgt.join(n);
            if dest.exists() {
                std::fs::remove_dir_all(&dest)?;
            }
            copy_dir(&p.skills_dir().join(n), &dest)?;
            if hcfg.is_some() {
                apply_controls(&dest, ctl)?;
            }
        }
        let mut skills = Map::new();
        let mut names: Vec<&String> = controls.iter().map(|(n, _)| n).collect();
        names.sort();
        for n in names {
            skills.insert(n.clone(), lock["skills"][n]["sha256"].clone());
        }
        let m = json!({"harness": harness, "skills": skills, "version": lock["version"]});
        std::fs::write(
            &manifest,
            serde_json::to_string_pretty(&m).unwrap_or_default(),
        )
    })();
    if let Err(e) = res {
        r.out(format!("FAIL  {e}"));
        r.fix(format!("make {} writable, then rerun", tgt.display()));
        return r.done(1);
    }
    r.out(format!(
        "installed {} skills for {harness} into {}",
        controls.len(),
        tgt.display()
    ));
    r.done(0)
}

/// `--verify`: 0 when the lock matches, 4 on drift.
pub fn verify(p: &Plugin) -> Report {
    let mut r = Report::new();
    let probs = verify_lock(p);
    if probs.is_empty() {
        r.out(format!(
            "skills.lock.json matches {} skills",
            skill_names(&p.skills_dir()).len()
        ));
        return r.done(0);
    }
    for x in &probs {
        r.out(format!("DRIFT {x}"));
    }
    r.fix("review the skill change, then the owner re-pins skills.lock.json in a reviewed PR");
    r.done(EXIT_DRIFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_subset() {
        let v = load_yaml("# c\nharness: x\nversion: \"2.0.0\"\nskills:\n  a:\n    tools: [Read, Grep]\n    fresh: true # note\n  b:\n    menus: [M]\n").unwrap();
        assert_eq!(v["version"], "2.0.0");
        assert_eq!(v["skills"]["a"]["tools"][1], "Grep");
        assert_eq!(v["skills"]["a"]["fresh"], true);
        assert_eq!(v["skills"]["b"]["menus"][0], "M");
    }

    fn fake_plugin() -> (tempfile::TempDir, Plugin) {
        let d = tempfile::tempdir().unwrap();
        let s = d.path().join("skills").join("demo");
        std::fs::create_dir_all(&s).unwrap();
        std::fs::write(
            s.join("SKILL.md"),
            "---\nname: demo\nmetadata:\n  version: \"1.0.0\"\n---\nBody\n",
        )
        .unwrap();
        let p = Plugin {
            root: d.path().to_path_buf(),
        };
        let (h, n) = dir_hash(&s);
        let lock = json!({"schema": 1, "algorithm": "sha256", "version": "1.0.0", "skills": {"demo": {"sha256": h, "files": n, "version": "1.0.0"}}});
        std::fs::write(p.lock_path(), lock.to_string()).unwrap();
        (d, p)
    }

    #[test]
    fn install_plain_and_detect_drift() {
        let (_d, p) = fake_plugin();
        assert!(verify_lock(&p).is_empty());
        let t = tempfile::tempdir().unwrap();
        let r = install(&p, "custom", Some(t.path()), false);
        assert_eq!(r.code, 0, "{r:?}");
        assert!(t.path().join("demo/SKILL.md").is_file());
        assert_eq!(
            install(&p, "custom", Some(t.path()), false).code,
            0,
            "reinstall over own folder"
        );
        std::fs::create_dir_all(t.path().join("foreign")).unwrap();
        std::fs::write(p.skills_dir().join("demo/extra.md"), "x").unwrap();
        assert_eq!(verify(&p).code, EXIT_DRIFT);
    }

    #[test]
    fn refuses_foreign_folder() {
        let (_d, p) = fake_plugin();
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("demo")).unwrap();
        assert_eq!(
            install(&p, "custom", Some(t.path()), false).code,
            EXIT_FOREIGN
        );
    }

    #[test]
    fn custom_without_target_stops() {
        let (_d, p) = fake_plugin();
        assert_eq!(install(&p, "custom", None, true).code, 2);
    }
}
