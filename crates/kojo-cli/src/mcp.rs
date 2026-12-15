//! `kojo mcp`: a stdio MCP server (newline-delimited JSON-RPC 2.0). Tools: doctor, preflight,
//! guard_check, card_status, handoff. Read-only: no tool writes files, pushes, merges or posts.

use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    let root = json!({"type": "string", "description": "Optional. Must be the server's own repo root; any other folder is refused."});
    json!([
        {"name": "doctor", "description": "Run kojo doctor: is the repo, kojo.json, hooks, adapters, routines and MCP wiring ready. One FIX per problem.",
         "inputSchema": {"type": "object", "properties": {"repo_root": root}}},
        {"name": "preflight", "description": "What one station can and cannot reach before its first card: repo, tracker, CI, preview, queue (signals for watch).",
         "inputSchema": {"type": "object", "properties": {"station": {"type": "string", "enum": kojo_core::stations::names()}, "repo_root": root}, "required": ["station"]}},
        {"name": "guard_check", "description": "Ask the Kojo guard whether a shell command would be allowed, asked about or denied, and why. Runs nothing.",
         "inputSchema": {"type": "object", "properties": {"command": {"type": "string"}, "repo_root": root}, "required": ["command"]}},
        {"name": "card_status", "description": "Local status of one card (for example ABC-123): its branches, head commit, ahead and behind the base branch. Reads git only.",
         "inputSchema": {"type": "object", "properties": {"card": {"type": "string"}, "repo_root": root}, "required": ["card"]}},
        {"name": "handoff", "description": "Render the five-part handoff post for a card: what happened, why, evidence, what is next, needed from the owner, and what did not run. Returns text; posts nothing.",
         "inputSchema": {"type": "object", "properties": {
            "card": {"type": "string"}, "station": {"type": "string"}, "what_happened": {"type": "string"}, "why": {"type": "string"},
            "evidence": {"type": "string"}, "next": {"type": "string"}, "needed_from_owner": {"type": "string"}, "did_not_run": {"type": "string"}},
          "required": ["card", "station", "what_happened", "why", "evidence", "next"]}}
    ])
}

/// The server's own repo. A repo_root that names any other folder is refused: a tool must not
/// run git or read kojo.json in a folder the agent picked (its config could run commands).
fn root_of(args: &Value, default: &Path) -> Result<PathBuf, String> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    match args.get("repo_root").and_then(Value::as_str) {
        Some(r) if !r.is_empty() => {
            if canon(Path::new(r)) == canon(default) {
                Ok(default.to_path_buf())
            } else {
                Err(format!(
                    "repo_root {r} is not this server's repo ({}); kojo mcp only works on the repo it was started in",
                    default.display()
                ))
            }
        }
        _ => Ok(default.to_path_buf()),
    }
}

fn card_status(root: &Path, card: &str) -> Result<Value, String> {
    let key = card.trim();
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("card must look like ABC-123".into());
    }
    let cfg = kojo_core::config::load(root).ok();
    let base = cfg
        .as_ref()
        .map(|c| c.base_branch())
        .unwrap_or_else(|| "main".into());
    let refs = kojo_core::git::git_line(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
    );
    let lower = key.to_ascii_lowercase();
    let mut branches = Vec::new();
    let heads: Vec<String> = kojo_core::git::git_line(
        root,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )
    .lines()
    .map(String::from)
    .collect();
    let is_head = |n: &str| heads.iter().any(|h| h == n);
    for r in refs
        .lines()
        .filter(|r| r.to_ascii_lowercase().contains(&lower))
    {
        let sha = kojo_core::git::git_line(root, &["rev-parse", r]);
        // A remote ref whose local branch has the same head says nothing new: list it once.
        if let Some((_, name)) = r.split_once('/').filter(|_| !is_head(r)) {
            if is_head(name) && kojo_core::git::git_line(root, &["rev-parse", name]) == sha {
                continue;
            }
        }
        let subject = kojo_core::git::git_line(root, &["log", "-1", "--format=%s", r]);
        let when = kojo_core::git::git_line(root, &["log", "-1", "--format=%cI", r]);
        let counts = kojo_core::git::git_line(
            root,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{base}...{r}"),
            ],
        );
        let mut it = counts.split_whitespace();
        let behind = it.next().and_then(|x| x.parse::<u64>().ok());
        let ahead = it.next().and_then(|x| x.parse::<u64>().ok());
        branches.push(json!({"ref": r, "head": sha, "subject": subject, "committed": when, "ahead": ahead, "behind": behind}));
    }
    Ok(json!({"card": key, "base": base, "branches": branches,
        "note": if branches.is_empty() { "no local or fetched branch names this card; the tracker card is the source of truth" } else { "git view only; the tracker card is the source of truth" }}))
}

/// Largest single field and whole handoff text (bytes of text returned to the agent).
const HANDOFF_FIELD_MAX: usize = 2000;
const HANDOFF_MAX: usize = 8000;

fn handoff(a: &Value) -> Result<String, String> {
    let get = |k: &str| a[k].as_str().map(str::trim).unwrap_or("");
    for k in [
        "card",
        "station",
        "what_happened",
        "why",
        "evidence",
        "next",
    ] {
        if get(k).is_empty() {
            return Err(format!("{k} is required"));
        }
    }
    // A post is read cold and fits one comment: cap each part and the whole text.
    for k in [
        "card",
        "station",
        "what_happened",
        "why",
        "evidence",
        "next",
        "needed_from_owner",
        "did_not_run",
    ] {
        let cap = if matches!(k, "card" | "station") {
            80
        } else {
            HANDOFF_FIELD_MAX
        };
        if get(k).chars().count() > cap {
            return Err(format!(
                "{k} is {} characters; the limit is {cap}. Shorten it and link the proof instead",
                get(k).chars().count()
            ));
        }
    }
    let needed = if get("needed_from_owner").is_empty() {
        "Nothing."
    } else {
        get("needed_from_owner")
    };
    let dnr = if get("did_not_run").is_empty() {
        "Nothing skipped."
    } else {
        get("did_not_run")
    };
    let text = format!(
        "**{} handoff from {}**\n\n**What happened:** {}\n\n**Why:** {}\n\n**Evidence:** {}\n\n**What is next:** {}\n\n**Needed from the owner:** {}\n\n**What did not run:** {}\n\nWritten by Kojo ({})\n",
        get("card"), get("station"), get("what_happened"), get("why"), get("evidence"), get("next"), needed, dnr, get("station")
    );
    if text.len() > HANDOFF_MAX {
        return Err(format!(
            "the handoff is {} bytes; the limit is {HANDOFF_MAX}. Shorten it and link the proof instead",
            text.len()
        ));
    }
    if text.contains('\u{2014}') {
        return Err("the handoff contains an em dash; use a comma, colon or period".into());
    }
    Ok(text)
}

fn call(name: &str, args: &Value, default_root: &Path) -> Result<Value, String> {
    let root = root_of(args, default_root)?;
    match name {
        "doctor" => Ok(crate::doctor::report_json(&root)),
        "preflight" => crate::doctor::station_json(&root, args["station"].as_str().unwrap_or("")),
        "guard_check" => {
            let cmd = args["command"].as_str().ok_or("command is required")?;
            let raw = json!({"tool_name": "Bash", "tool_input": {"command": cmd}}).to_string();
            let tamper = std::env::current_exe()
                .map(|e| kojo_core::guard::tamper_state(&e, Some(&root)))
                .unwrap_or(kojo_core::guard::Tamper::Missing);
            let d = kojo_core::guard::decide(&raw, Some(&root), tamper);
            Ok(
                json!({"command": cmd, "permission": format!("{:?}", d.permission).to_ascii_lowercase(), "reason": d.reason}),
            )
        }
        "card_status" => card_status(&root, args["card"].as_str().unwrap_or("")),
        "handoff" => handoff(args).map(|t| json!({"text": t})),
        other => Err(format!("unknown tool {other}")),
    }
}

/// One JSON-RPC message in, at most one response out.
pub fn handle(msg: &Value, default_root: &Path) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "kojo", "version": kojo_core::VERSION},
            "instructions": "Kojo tools are read-only: doctor, per-station preflight, guard checks, card status and handoff text. None of them push, merge or post."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = msg["params"].get("arguments").cloned().unwrap_or(json!({}));
            Ok(match call(name, &args, default_root) {
                Ok(v) => {
                    let text = v
                        .get("text")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .unwrap_or_else(|| serde_json::to_string_pretty(&v).unwrap_or_default());
                    json!({"content": [{"type": "text", "text": text}], "structuredContent": v, "isError": false})
                }
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            })
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err(json!({"code": -32601, "message": format!("method not found: {method}")})),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

/// Serve on stdin and stdout until stdin closes.
pub fn run(root: &Path) -> i32 {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) if batch.is_empty() => Some(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": "invalid request: an empty batch"}}),
            ),
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|m| handle(m, root)).collect();
                (!r.is_empty()).then(|| Value::Array(r))
            }
            Ok(m) => handle(&m, root),
            Err(e) => Some(
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}),
            ),
        };
        if let Some(r) = reply {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_five_tools_and_answers_initialize() {
        let d = tempfile::tempdir().unwrap();
        let init = handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}), d.path()).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            d.path()
        )
        .is_none());
        let l = handle(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            d.path(),
        )
        .unwrap();
        let names: Vec<&str> = l["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "doctor",
                "preflight",
                "guard_check",
                "card_status",
                "handoff"
            ]
        );
        let bad = handle(
            &json!({"jsonrpc": "2.0", "id": 3, "method": "nope"}),
            d.path(),
        )
        .unwrap();
        assert_eq!(bad["error"]["code"], -32601);
    }

    /// Round 12 (Sentinel 2, Critic B1): a repo_root other than the server's own is refused.
    #[test]
    fn mcp_tools_refuse_a_foreign_repo_root() {
        let mine = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let call = |root: &Path| {
            handle(
                &json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "card_status", "arguments": {"card": "ABC-1", "repo_root": root.display().to_string()}}}),
                mine.path(),
            )
            .unwrap()
        };
        let r = call(other.path());
        assert_eq!(r["result"]["isError"], true, "{r}");
        assert!(r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not this server's repo"));
        for name in ["doctor", "preflight", "guard_check", "card_status"] {
            let r = handle(
                &json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": name, "arguments": {"station": "maker", "command": "true", "card": "ABC-1", "repo_root": other.path().display().to_string()}}}),
                mine.path(),
            )
            .unwrap();
            assert_eq!(r["result"]["isError"], true, "{name}: {r}");
        }
        assert_eq!(call(mine.path())["result"]["isError"], false);
    }

    #[test]
    fn handoff_needs_its_parts_and_renders_five_sections() {
        let ok = handoff(&json!({"card": "ABC-1", "station": "maker", "what_happened": "built it", "why": "spec", "evidence": "PR 4 at abc123", "next": "critic"})).unwrap();
        for h in [
            "What happened",
            "Why",
            "Evidence",
            "What is next",
            "Needed from the owner",
            "What did not run",
            "Written by Kojo (maker)",
        ] {
            assert!(ok.contains(h), "{h}");
        }
        assert!(handoff(&json!({"card": "ABC-1"})).is_err());
    }

    #[test]
    fn handoff_output_is_capped() {
        let big = "x".repeat(HANDOFF_FIELD_MAX + 1);
        let e = handoff(&json!({"card": "ABC-1", "station": "maker", "what_happened": big, "why": "s", "evidence": "e", "next": "n"})).unwrap_err();
        assert!(e.contains("what_happened") && e.contains("limit"), "{e}");
        // Every field under its cap can still add up to more than the whole-text cap.
        let f = "y".repeat(HANDOFF_FIELD_MAX);
        let e = handoff(&json!({"card": "ABC-1", "station": "maker", "what_happened": f, "why": f, "evidence": f, "next": f, "needed_from_owner": f})).unwrap_err();
        assert!(e.contains("bytes"), "{e}");
        let ok = "z".repeat(HANDOFF_FIELD_MAX);
        assert!(handoff(&json!({"card": "ABC-1", "station": "maker", "what_happened": ok, "why": "s", "evidence": "e", "next": "n"})).is_ok());
    }

    #[test]
    fn card_status_lists_a_branch_once_when_local_and_remote_match() {
        let up = tempfile::tempdir().unwrap();
        let g = |d: &Path, a: &[&str]| {
            let o = kojo_core::git::command(Some(d))
                .args(a)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "{a:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        };
        g(up.path(), &["init", "-q", "-b", "main"]);
        g(up.path(), &["commit", "-q", "--allow-empty", "-m", "one"]);
        g(up.path(), &["branch", "kojo/ABC-1-work"]);
        let w = tempfile::tempdir().unwrap();
        g(w.path(), &["clone", "-q", up.path().to_str().unwrap(), "."]);
        g(w.path(), &["checkout", "-q", "kojo/ABC-1-work"]);
        let v = card_status(w.path(), "ABC-1").unwrap();
        let names: Vec<&str> = v["branches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["ref"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["kojo/ABC-1-work"], "{v}");
        // A remote branch that has moved past the local one is still shown.
        g(up.path(), &["checkout", "-q", "kojo/ABC-1-work"]);
        g(up.path(), &["commit", "-q", "--allow-empty", "-m", "two"]);
        g(w.path(), &["fetch", "-q", "origin"]);
        let v = card_status(w.path(), "ABC-1").unwrap();
        assert_eq!(v["branches"].as_array().unwrap().len(), 2, "{v}");
    }

    #[test]
    fn card_status_rejects_odd_keys() {
        let d = tempfile::tempdir().unwrap();
        assert!(card_status(d.path(), "ABC-1; rm -rf /").is_err());
        assert!(card_status(d.path(), "ABC-1").unwrap()["branches"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
