//! Portable routine specs (routines/*.json in the Kojo repo, embedded here) and their
//! runtime forms: cron, Claude Code, Grok Bot and GitHub Actions. Forms are printed or
//! written as files under .kojo/routines/<runtime>/; nothing is scheduled, pushed or enabled.

use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

const SPECS: [&str; 7] = [
    include_str!("../../../routines/watch-prod-signal-poll.json"),
    include_str!("../../../routines/recorder-daily-digest.json"),
    include_str!("../../../routines/recorder-weekly-audit.json"),
    include_str!("../../../routines/foreman-weekly-sweep.json"),
    include_str!("../../../routines/intake-poll.json"),
    include_str!("../../../routines/stale-card-nudge.json"),
    include_str!("../../../routines/loop-watchdog.json"),
];

/// Runtimes `kojo routines print` knows.
pub const RUNTIMES: [&str; 4] = ["cron", "claude-code", "grok-bot", "github-actions"];
/// Where installed forms live in a target repo.
pub const DIR: &str = ".kojo/routines";

#[derive(Debug, Clone, Deserialize)]
pub struct Trigger {
    pub schedule: String,
    #[serde(default = "utc")]
    pub timezone: String,
}

fn utc() -> String {
    "UTC".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Routine {
    pub name: String,
    pub station: String,
    pub title: String,
    pub trigger: Trigger,
    pub adapter: String,
    pub needs: Vec<String>,
    pub prompt: String,
}

pub fn all() -> Vec<Routine> {
    SPECS
        .iter()
        .map(|s| serde_json::from_str(s).expect("embedded routine parses"))
        .collect()
}

pub fn find(name: &str) -> Option<Routine> {
    all().into_iter().find(|r| r.name == name)
}

/// Fills {{placeholders}} from kojo.json. Returns the text and the placeholders left unfilled.
pub fn fill(text: &str, cfg: Option<&Value>) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut left = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let key = after[..j].trim();
        match value_for(key, cfg) {
            Some(v) => out.push_str(&v),
            None => {
                out.push_str(&format!("<{key}>"));
                if !left.iter().any(|k| k == key) {
                    left.push(key.to_string());
                }
            }
        }
        rest = &after[j + 2..];
    }
    out.push_str(rest);
    (out, left)
}

fn value_for(key: &str, cfg: Option<&Value>) -> Option<String> {
    let c = cfg?;
    if key == "team" {
        return crate::config::team_key_of(c.pointer("/repo/issueKeyPattern")?.as_str()?);
    }
    let v = c.pointer(&format!("/{}", key.replace('.', "/")))?;
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let placeholder = ["your-org/your-repo", "your-handle"];
    (!s.is_empty() && !placeholder.contains(&s.as_str())).then_some(s)
}

/// Standard base64. The prompt goes into the workflow encoded, so nothing in it (a `${{` expression from
/// kojo.json, a line that ends a heredoc) can be read by GitHub Actions or the shell as code.
fn b64(s: &str) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in s.as_bytes().chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The marker every written form carries, one per routine, so doctor can find it.
pub fn marker(name: &str) -> String {
    format!("kojo-routine: {name}")
}

/// The files one runtime needs: (file name, contents).
pub fn render(runtime: &str, cfg: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    let rs = all();
    let repo = value_for("repo.name", cfg).unwrap_or_else(|| "<repo>".into());
    match runtime {
        "cron" => {
            let mut s = format!("# Kojo routines for {repo}. Times are UTC. Install with: crontab -e (paste), after setting KOJO_AGENT_CMD\n# to your runtime's headless command that reads a prompt on stdin. Kojo does not edit your crontab.\nCRON_TZ=UTC\nKOJO_AGENT_CMD=set-me\n");
            for r in &rs {
                s += &format!(
                    "# {} ({}; station {}, needs {})\n{} cd \"$KOJO_REPO\" && kojo routines prompt {} | $KOJO_AGENT_CMD\n",
                    marker(&r.name),
                    r.title,
                    r.station,
                    r.needs.join(", "),
                    r.trigger.schedule,
                    r.name
                );
            }
            s = s.replace("KOJO_AGENT_CMD=set-me\n", "KOJO_AGENT_CMD=set-me\nKOJO_REPO=set-me-to-the-repo-path\n");
            Ok(vec![("crontab.txt".into(), s)])
        }
        "claude-code" | "grok-bot" => {
            let claude = runtime == "claude-code";
            let mut s = format!(
                "# Kojo routines for {repo} ({})\n\n{}\n",
                if claude { "Claude Code" } else { "Grok Bot" },
                if claude {
                    "Paste each prompt into a Claude Code scheduled task with its schedule, or run it headless from cron: claude -p \"$(kojo routines prompt <name>)\". Times are UTC."
                } else {
                    "Paste each block into Grok Bot as one message; it creates the routine after the owner approves. Times are UTC."
                }
            );
            for r in &rs {
                let (p, _) = fill(&r.prompt, cfg);
                let block = if claude {
                    p.clone()
                } else {
                    format!("Create a routine named \"kojo {}\" for the {} station that runs on the cron schedule {} ({}). Each run, do this:\n\n{p}", r.name, r.station, r.trigger.schedule, r.trigger.timezone)
                };
                s += &format!(
                    "\n## {}\n\n<!-- {} -->\n- Station: {}\n- Schedule: `{}` ({})\n- Needs: {}\n\n```text\n{block}\n```\n",
                    r.title,
                    marker(&r.name),
                    r.station,
                    r.trigger.schedule,
                    r.trigger.timezone,
                    r.needs.join(", ")
                );
            }
            let name = if claude { "claude-code.md" } else { "grok-bot.md" };
            Ok(vec![(name.into(), s)])
        }
        "github-actions" => Ok(rs
            .iter()
            .map(|r| {
                let (p, _) = fill(&r.prompt, cfg);
                let y = format!(
                    "# {}\n# Written by kojo as a file only. Review it, then move it to .github/workflows/ yourself.\n# Kojo never pushes or enables a workflow. Set the repo variable KOJO_AGENT_CMD to your\n# runtime's headless command (reads the prompt on stdin) and its secrets in the runner.\nname: kojo {}\non:\n  schedule:\n    - cron: \"{}\"\n  workflow_dispatch: {{}}\npermissions:\n  contents: read\njobs:\n  run:\n    runs-on: ubuntu-latest\n    timeout-minutes: 30\n    steps:\n      - uses: actions/checkout@v4\n      - name: Write the {} prompt\n        run: |\n          echo '{}' | base64 -d > \"$RUNNER_TEMP/prompt.txt\"\n      - name: Run the {} station\n        env:\n          KOJO_AGENT_CMD: ${{{{ vars.KOJO_AGENT_CMD }}}}\n        run: $KOJO_AGENT_CMD < \"$RUNNER_TEMP/prompt.txt\"\n",
                    marker(&r.name),
                    r.name,
                    r.trigger.schedule,
                    r.station,
                    b64(&p),
                    r.station
                );
                (format!("kojo-{}.yml", r.name), y)
            })
            .collect()),
        other => Err(format!(
            "unknown runtime {other}; use one of {}",
            RUNTIMES.join(", ")
        )),
    }
}

/// Everything `kojo routines print <runtime>` shows.
pub fn print(runtime: &str, cfg: Option<&Value>) -> Result<String, String> {
    let files = render(runtime, cfg)?;
    if files.len() == 1 {
        return Ok(files[0].1.clone());
    }
    Ok(files
        .iter()
        .map(|(n, c)| format!("# ---- {n}\n{c}"))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Writes the forms under <root>/.kojo/routines/<runtime>/. Returns the written paths.
/// A file that exists and differs from the rendered form was edited by hand: it is kept unless
/// `force` (nothing is written when any file would be overwritten).
pub fn install(
    root: &Path,
    runtime: &str,
    cfg: Option<&Value>,
    force: bool,
) -> Result<Vec<PathBuf>, String> {
    let files = render(runtime, cfg)?;
    let dir = root.join(DIR).join(runtime);
    if !force {
        let edited: Vec<String> = files
            .iter()
            .filter(|(n, c)| std::fs::read_to_string(dir.join(n)).is_ok_and(|old| old != *c))
            .map(|(n, _)| format!("{DIR}/{runtime}/{n}"))
            .collect();
        if !edited.is_empty() {
            return Err(format!(
                "{} differ from what kojo would write (edited by hand?): {}. Nothing was changed. FIX: keep them, or rerun with --force to overwrite",
                edited.len(),
                edited.join(", ")
            ));
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for (n, c) in files {
        let p = dir.join(n);
        std::fs::write(&p, c).map_err(|e| format!("cannot write {}: {e}", p.display()))?;
        out.push(p);
    }
    Ok(out)
}

/// Routine names with no installed form under .kojo/routines/ for any runtime.
pub fn missing(root: &Path) -> Vec<String> {
    let mut text = String::new();
    for rt in RUNTIMES {
        let d = root.join(DIR).join(rt);
        for e in std::fs::read_dir(&d)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
        {
            text += &std::fs::read_to_string(e.path()).unwrap_or_default();
        }
    }
    all()
        .into_iter()
        .filter(|r| {
            !text.contains(&format!("{}\n", marker(&r.name)))
                && !text.contains(&format!("{} ", marker(&r.name)))
        })
        .map(|r| r.name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg() -> Value {
        json!({"repo": {"name": "acme/app", "ownerHandle": "pat", "defaultBaseBranch": "develop", "issueKeyPattern": "^APP-[0-9]+$", "maxWipPrs": 3},
               "adapters": {"tracker": {"kind": "github-issues"}, "signals": {"kind": "webhook"}, "vcs": {"kind": "git"}}})
    }

    #[test]
    fn the_minimum_set_ships_with_generic_prompts() {
        let rs = all();
        let names: Vec<&str> = rs.iter().map(|r| r.name.as_str()).collect();
        for n in [
            "watch-prod-signal-poll",
            "recorder-daily-digest",
            "recorder-weekly-audit",
            "foreman-weekly-sweep",
            "intake-poll",
            "stale-card-nudge",
            "loop-watchdog",
        ] {
            assert!(names.contains(&n), "{n}");
        }
        for r in &rs {
            assert!(
                !r.trigger.schedule.is_empty() && !r.station.is_empty() && !r.adapter.is_empty()
            );
            assert!(
                r.prompt.contains("{{repo.name}}"),
                "{} uses config placeholders",
                r.name
            );
            for bad in ["Linear", "Slack", "PostHog"] {
                assert!(
                    !r.prompt.contains(bad) && !r.title.contains(bad),
                    "{} names {bad}",
                    r.name
                );
            }
        }
    }

    /// A kojo.json value must not become workflow code: it is written base64-encoded.
    #[test]
    fn github_actions_prompt_is_encoded_so_an_expression_cannot_inject() {
        let mut c = cfg();
        c["repo"]["name"] = json!("x ${{ secrets.TOKEN }}\nKOJO_PROMPT\necho pwned");
        let files = render("github-actions", Some(&c)).unwrap();
        for (_, y) in &files {
            assert!(
                !y.contains("secrets.TOKEN"),
                "expression left in the workflow"
            );
            assert!(!y.contains("pwned") && !y.contains("KOJO_PROMPT"));
            assert!(y.contains("base64 -d"));
            // The only expression is the repo variable the template itself names.
            assert_eq!(y.matches("${{").count(), 1, "{y}");
        }
        let y = &files[0].1;
        let enc = y
            .split("echo '")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap();
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("echo '{enc}' | base64 -d"))
            .output()
            .unwrap();
        let back = String::from_utf8_lossy(&o.stdout);
        assert!(
            back.contains("secrets.TOKEN") && back.contains("pwned"),
            "round trip: {back}"
        );
    }

    #[test]
    fn fill_uses_config_and_marks_what_is_unknown() {
        let (t, left) = fill(
            "{{repo.name}} {{team}} {{repo.maxWipPrs}} {{nope.x}}",
            Some(&cfg()),
        );
        assert_eq!(t, "acme/app APP 3 <nope.x>");
        assert_eq!(left, vec!["nope.x".to_string()]);
        let (t, left) = fill("{{repo.name}}", None);
        assert_eq!(t, "<repo.name>");
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn every_runtime_renders_every_routine() {
        for rt in RUNTIMES {
            let files = render(rt, Some(&cfg())).unwrap();
            let all_text: String = files.iter().map(|f| f.1.clone()).collect();
            for r in all() {
                assert!(all_text.contains(&marker(&r.name)), "{rt} lacks {}", r.name);
            }
            for p in ["{{repo", "{{team", "{{adapters"] {
                assert!(!all_text.contains(p), "{rt} left a placeholder {p}");
            }
        }
        let gh = render("github-actions", Some(&cfg())).unwrap();
        assert_eq!(gh.len(), 7);
        assert!(
            gh[0].1.contains("schedule:")
                && gh[0].1.contains("vars.KOJO_AGENT_CMD")
                && gh[0].1.contains("never pushes")
        );
        assert!(render("launchd", None).is_err());
    }

    #[test]
    fn install_keeps_hand_edits_unless_forced() {
        let d = tempfile::tempdir().unwrap();
        let f = install(d.path(), "cron", Some(&cfg()), false)
            .unwrap()
            .remove(0);
        // Same content again is fine (idempotent).
        install(d.path(), "cron", Some(&cfg()), false).unwrap();
        let mine = format!(
            "{}\n# my own schedule\n",
            std::fs::read_to_string(&f).unwrap()
        );
        std::fs::write(&f, &mine).unwrap();
        let e = install(d.path(), "cron", Some(&cfg()), false).unwrap_err();
        assert!(
            e.contains("--force") && e.contains("Nothing was changed"),
            "{e}"
        );
        assert_eq!(std::fs::read_to_string(&f).unwrap(), mine, "hand edit kept");
        install(d.path(), "cron", Some(&cfg()), true).unwrap();
        assert!(!std::fs::read_to_string(&f)
            .unwrap()
            .contains("my own schedule"));
    }

    #[test]
    fn install_writes_files_and_missing_tracks_them() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(missing(d.path()).len(), 7);
        let written = install(d.path(), "cron", Some(&cfg()), false).unwrap();
        assert_eq!(written.len(), 1);
        assert!(missing(d.path()).is_empty());
        // GitHub Actions forms land under .kojo, never in .github/workflows.
        install(d.path(), "github-actions", None, false).unwrap();
        assert!(!d.path().join(".github").exists());
    }
}
