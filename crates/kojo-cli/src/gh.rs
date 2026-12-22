//! A GitHub PR snapshot built with the `gh` CLI, so `kojo check ready --pr N` works without the
//! edge. This is a VCS adapter: it only normalizes what GitHub reports into a `PrSnapshot`; every
//! decision stays in `gates::ready`. Any read that fails makes the snapshot an error (unknown).

use kojo_core::protocol::{CheckRun, PrSnapshot};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

const PR_FIELDS: &str = "headRefOid,baseRefName,mergeable,statusCheckRollup,labels,state";
const THREADS: &str = "query($o:String!,$n:String!,$p:Int!){repository(owner:$o,name:$n){pullRequest(number:$p){reviewThreads(first:100){totalCount nodes{isResolved}}}}}";

fn gh(root: &Path, args: &[&str]) -> Result<Value, String> {
    let out = Command::new("gh")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run gh ({e})"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("gh {} failed: {}", args[0], err.trim()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("gh {} gave no JSON: {e}", args[0]))
}

/// pass, fail or pending for one check run or status context.
fn check_state(c: &Value) -> &'static str {
    let up = |k: &str| c[k].as_str().unwrap_or("").to_ascii_uppercase();
    if c["__typename"] == "StatusContext"
        || (c.get("state").is_some() && c.get("conclusion").is_none())
    {
        return match up("state").as_str() {
            "SUCCESS" => "pass",
            "FAILURE" | "ERROR" => "fail",
            _ => "pending",
        };
    }
    if up("status") != "COMPLETED" {
        return "pending";
    }
    match up("conclusion").as_str() {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => "pass",
        _ => "fail",
    }
}

/// The latest run per check name (a rerun replaces the earlier result).
fn checks(rollup: &Value) -> Vec<CheckRun> {
    let mut latest: BTreeMap<String, (String, &Value)> = BTreeMap::new();
    for c in rollup.as_array().into_iter().flatten() {
        let name = c["name"]
            .as_str()
            .or(c["context"].as_str())
            .unwrap_or("?")
            .to_string();
        let stamp = ["completedAt", "startedAt", "createdAt"]
            .iter()
            .find_map(|k| c[*k].as_str())
            .unwrap_or("")
            .to_string();
        if latest.get(&name).is_none_or(|(s, _)| stamp >= *s) {
            latest.insert(name, (stamp, c));
        }
    }
    latest
        .into_iter()
        .map(|(name, (_, c))| CheckRun {
            name,
            state: check_state(c).into(),
        })
        .collect()
}

pub fn pr_snapshot(root: &Path, pr: u64, base: &str, sha: &str) -> Result<PrSnapshot, String> {
    let n = pr.to_string();
    let v = gh(root, &["pr", "view", &n, "--json", PR_FIELDS])?;
    let repo = gh(root, &["repo", "view", "--json", "nameWithOwner"])?["nameWithOwner"]
        .as_str()
        .ok_or("gh repo view gave no nameWithOwner")?
        .to_string();
    let (owner, name) = repo.split_once('/').ok_or("repo name has no owner")?;
    let t = gh(
        root,
        &[
            "api",
            "graphql",
            "-f",
            &format!("query={THREADS}"),
            "-F",
            &format!("o={owner}"),
            "-F",
            &format!("n={name}"),
            "-F",
            &format!("p={n}"),
        ],
    )?;
    let threads = &t["data"]["repository"]["pullRequest"]["reviewThreads"];
    let nodes = threads["nodes"]
        .as_array()
        .ok_or("gh gave no review threads")?;
    // More than 100 threads would hide some; unknown is never ready.
    let unresolved = (threads["totalCount"].as_u64() == Some(nodes.len() as u64))
        .then(|| nodes.iter().filter(|x| x["isResolved"] != true).count() as u32);
    // A base the repo lacks (the default "staging" with no kojo.json) makes compare 404. Leave
    // behind_by unknown, which is never ready, so the gate also says "base is X, not Y".
    let behind_by = gh(
        root,
        &["api", &format!("repos/{repo}/compare/{base}...{sha}")],
    )
    .ok()
    .and_then(|c| c["behind_by"].as_u64())
    .map(|b| b as u32);
    let str_of = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Ok(PrSnapshot {
        state: str_of("state").to_ascii_lowercase(),
        head_sha: str_of("headRefOid"),
        base_branch: str_of("baseRefName"),
        behind_by,
        mergeable: match str_of("mergeable").as_str() {
            "MERGEABLE" => "clean",
            "CONFLICTING" => "conflicting",
            _ => "unknown",
        }
        .into(),
        checks: checks(&v["statusCheckRollup"]),
        unresolved_threads: unresolved,
        labels: v["labels"].as_array().map(|ls| {
            ls.iter()
                .filter_map(|l| l["name"].as_str().map(String::from))
                .collect()
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn check_runs_and_status_contexts_reduce_to_pass_fail_pending() {
        let rollup = json!([
            {"name": "ci", "status": "COMPLETED", "conclusion": "FAILURE", "completedAt": "2026-12-01T00:00:00Z"},
            {"name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "completedAt": "2026-12-02T00:00:00Z"},
            {"name": "lint", "status": "IN_PROGRESS"},
            {"__typename": "StatusContext", "context": "deploy", "state": "ERROR"},
            {"name": "docs", "status": "COMPLETED", "conclusion": "SKIPPED"}
        ]);
        let got: Vec<(String, String)> = checks(&rollup)
            .into_iter()
            .map(|c| (c.name, c.state))
            .collect();
        let want = [
            ("ci", "pass"),
            ("deploy", "fail"),
            ("docs", "pass"),
            ("lint", "pending"),
        ];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())));
    }
}
