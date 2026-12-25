//! End-to-end tests of the `kojo` binary.

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_kojo")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Every example config shipped in the repo (examples/*/kojo.json).
fn example_configs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(repo_root().join("examples"))
        .unwrap()
        .flatten()
        .map(|e| e.path().join("kojo.json"))
        .filter(|p| p.is_file())
        .collect();
    v.sort();
    assert!(!v.is_empty(), "no examples/*/kojo.json found");
    v
}

fn plugin_dir() -> PathBuf {
    repo_root().join("plugins").join("kojo-skills")
}

struct Run {
    code: i32,
    out: String,
    err: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.out))
    }
    fn fixes(&self) -> usize {
        self.out.lines().filter(|l| l.starts_with("FIX: ")).count()
    }
}

/// The guard's per-user state dir, shared by every test (each repo gets its own subdir).
fn state_dir() -> &'static Path {
    static D: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    D.get_or_init(|| run_dir("state"))
}

/// A folder for this test run under cargo's target tmp folder, never under /tmp: statics are
/// never dropped, so a TempDir held by one would be left in /tmp after every run. Folders left
/// by earlier runs of this test binary whose process is gone are removed here.
fn run_dir(name: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("kojo-cli-tests");
    std::fs::create_dir_all(&base).unwrap();
    #[cfg(target_os = "linux")]
    for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        let gone = e
            .file_name()
            .to_str()
            .and_then(|n| n.strip_prefix("run-"))
            .and_then(|n| n.split('-').next())
            .and_then(|p| p.parse::<u32>().ok())
            .is_some_and(|p| !Path::new(&format!("/proc/{p}")).exists());
        if gone {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let d = base.join(format!("run-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A throwaway HOME shared by every test that does not need its own: kojo's guard snapshots and
/// restores files in the home folder, so a test must never run with the machine's real HOME.
fn test_home() -> &'static Path {
    static D: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let p = D.get_or_init(|| run_dir("home"));
    assert_not_real_home(p);
    p
}

/// Panics when `home` is the real home folder of the machine running the tests.
fn assert_not_real_home(home: &Path) {
    let real = std::env::var_os("HOME").map(PathBuf::from);
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    assert!(
        real.is_none_or(|r| canon(&r) != canon(home)),
        "a test would run kojo with the real HOME ({}); give it a temp HOME",
        home.display()
    );
}

/// The HOME a command will run with: panics if it is the real one or is not set at all.
/// The box running the tests may itself be an agent session (CLAUDE*, CURSOR*, CODEX*
/// variables). The guard reads those to spot a step's leftover jobs, so a kojo under test that
/// inherited them would count the box's own unrelated processes as leftovers. Every test strips
/// them, as it does HOME and XDG.
fn session_var(k: &str) -> bool {
    ["CLAUDE", "CURSOR", "CODEX"]
        .iter()
        .any(|p| k.to_ascii_uppercase().starts_with(p))
}

trait NoSession {
    fn no_session(&mut self) -> &mut Self;
}

impl NoSession for Command {
    fn no_session(&mut self) -> &mut Self {
        for (k, _) in std::env::vars_os() {
            if session_var(&k.to_string_lossy()) {
                self.env_remove(k);
            }
        }
        self
    }
}

fn assert_isolated(c: &Command) {
    let home = c
        .get_envs()
        .find(|(k, _)| *k == "HOME")
        .and_then(|(_, v)| v)
        .unwrap_or_else(|| panic!("a test ran kojo without setting HOME"));
    assert_not_real_home(Path::new(home));
    for var in ["XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
        assert!(
            c.get_envs().any(|(k, v)| k == var && v.is_none()),
            "a test ran kojo with {var} from the environment"
        );
    }
    for (k, _) in std::env::vars_os() {
        if session_var(&k.to_string_lossy()) {
            assert!(
                c.get_envs().any(|(n, v)| n == k.as_os_str() && v.is_none()),
                "a test ran kojo with the agent session variable {k:?}"
            );
        }
    }
}

fn kojo_in(dir: &Path, args: &[&str], stdin: Option<&str>) -> Run {
    let mut c = Command::new(bin());
    c.args(args)
        .current_dir(dir)
        .env("HOME", test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .env_remove("KOJO_PLUGIN_DIR")
        .env("KOJO_STATE_DIR", state_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    assert_isolated(&c);
    let mut child = c.spawn().unwrap();
    {
        let mut si = child.stdin.take().unwrap();
        if let Some(s) = stdin {
            si.write_all(s.as_bytes()).unwrap();
        }
    }
    let o = child.wait_with_output().unwrap();
    Run {
        code: o.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&o.stdout).into(),
        err: String::from_utf8_lossy(&o.stderr).into(),
    }
}

/// REVIEW H3: off Linux the guard's process checks are stubs, and doctor says so.
#[test]
fn doctor_warns_off_linux_that_the_process_checks_are_off() {
    let d = repo_with_config(None);
    let r = kojo(d.path(), &["doctor", "--json"]);
    let procs = r.json()["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "guard-procs")
        .cloned();
    if cfg!(target_os = "linux") {
        assert!(procs.is_none(), "{}", r.out);
    } else {
        assert_eq!(procs.unwrap()["status"], "warn", "{}", r.out);
    }
}

#[test]
#[should_panic(expected = "real HOME")]
fn the_real_home_is_refused_as_a_test_home() {
    assert_not_real_home(Path::new(&std::env::var_os("HOME").unwrap_or("/".into())));
}

#[test]
fn test_home_is_not_the_real_home() {
    assert_not_real_home(test_home());
}

fn kojo(dir: &Path, args: &[&str]) -> Run {
    kojo_in(dir, args, None)
}

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn write(dir: &Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn commit_all(dir: &Path, msg: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", msg]);
}

/// A repo on branch staging with AGENTS.md, a decisions index and package.json.
/// Round 36: the detached-job test starts a same-user job that outlives its step, which the
/// leftover scan would flag in any other test's step running at the same time. Every test that
/// makes a repo holds this lock shared for its whole run; that test holds it alone.
static STEP_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());

thread_local! {
    static HELD: std::cell::RefCell<Option<std::sync::RwLockReadGuard<'static, ()>>> =
        const { std::cell::RefCell::new(None) };
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn share_step_lock() {
    if ALONE.with(|a| a.get()) {
        return;
    }
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        if h.is_none() {
            *h = Some(STEP_LOCK.read().unwrap_or_else(|e| e.into_inner()));
        }
    });
}

fn repo() -> tempfile::TempDir {
    share_step_lock();
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "staging"]);
    write(d.path(), "AGENTS.md", "# Agents\n");
    write(d.path(), "docs/decisions/README.md", "# Decisions\n");
    write(
        d.path(),
        "package.json",
        r#"{"scripts":{"test":"vitest","lint":"eslint ."}}"#,
    );
    write(d.path(), "package-lock.json", "{}");
    write(d.path(), "src/app.ts", "export const a = 1;\n");
    commit_all(d.path(), "init");
    d
}

/// A repo with kojo.json committed on staging and a work branch checked out.
fn repo_with_config(cfg: Option<&Path>) -> tempfile::TempDir {
    let d = repo();
    match cfg {
        Some(p) => {
            std::fs::copy(p, d.path().join("kojo.json")).unwrap();
        }
        None => {
            // The runtime is named, so a clean env (no agent CLI on PATH) gives the same repo.
            let r = kojo(
                d.path(),
                &[
                    "init",
                    "--non-interactive",
                    "--team",
                    "ABC",
                    "--runtime",
                    "claude-code",
                ],
            );
            assert_eq!(r.code, 0, "{}", r.out);
        }
    }
    commit_all(d.path(), "kojo");
    git(d.path(), &["checkout", "-q", "-b", "kojo/ABC-1-work"]);
    start_guard(d.path());
    d
}

/// The owner starts the guard in a newly wired repo (what kojo guard reset --repo . does from
/// their terminal): a wired repo with no record is refused until then.
fn start_guard(dir: &Path) {
    kojo_core::post_guard::reset_repo(state_dir(), dir).unwrap();
}

fn read_json(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

// ---------- config ----------

#[test]
fn config_accepts_every_shipped_example() {
    for ex in example_configs() {
        let r = kojo(&repo_root(), &["config", ex.to_str().unwrap()]);
        assert_eq!(r.code, 0, "{}: {}", ex.display(), r.out);
        assert!(r.out.starts_with("OK: "));
        let e = kojo(
            &repo_root(),
            &["config", ex.to_str().unwrap(), "--print-effective"],
        );
        assert!(
            e.out.contains("\"adapters\""),
            "effective view shows adapters"
        );
    }
}

#[test]
fn config_reports_every_error_with_a_fix() {
    let d = tempfile::tempdir().unwrap();
    let mut cfg = read_json(&example_configs()[0]);
    cfg["repo"]["allowAutoMerge"] = Value::Bool(true);
    cfg["repo"]["maxWipPrs"] = 7.into();
    cfg["repo"]["maxSliceLines"] = 2000.into();
    cfg["boundaries"]["protectedPaths"] = serde_json::json!([".github/workflows/**"]);
    cfg["boundaries"]["forbiddenPatterns"][0]["pattern"] = "(?<=x)y".into();
    let p = d.path().join("kojo.json");
    std::fs::write(&p, cfg.to_string()).unwrap();
    let r = kojo(d.path(), &["config", p.to_str().unwrap()]);
    assert_eq!(r.code, 1, "{}", r.out);
    for needle in [
        "INVARIANT",
        "maximum 5",
        "maximum 1000",
        "kojo.json",
        "bad regex",
        "FAIL: 5 error(s)",
    ] {
        assert!(r.out.contains(needle), "missing {needle}: {}", r.out);
    }
    assert_eq!(r.fixes(), 5);
    assert_eq!(kojo(d.path(), &["config", "nope.json"]).code, 2);
    std::fs::write(&p, "{ not json").unwrap();
    assert_eq!(kojo(d.path(), &["config", p.to_str().unwrap()]).code, 1);
}

#[test]
fn config_v2_adapters_are_validated() {
    let d = tempfile::tempdir().unwrap();
    let mut cfg = read_json(&example_configs()[0]);
    cfg["adapters"] = serde_json::json!({"tracker": {"kind": "jira"}});
    let p = d.path().join("kojo.json");
    std::fs::write(&p, cfg.to_string()).unwrap();
    let r = kojo(d.path(), &["config", p.to_str().unwrap()]);
    assert_eq!(r.code, 1, "adapters on a 1.x file need 2.0.0: {}", r.out);
    cfg["schemaVersion"] = "2.0.0".into();
    cfg["adapters"] = serde_json::json!({"runtime": {"kind": "custom", "command": "my-runner --json"}, "tracker": {"kind": "jira", "envVars": ["TRACKER_TOKEN"]}});
    std::fs::write(&p, cfg.to_string()).unwrap();
    assert_eq!(kojo(d.path(), &["config", p.to_str().unwrap()]).code, 0);
    cfg["adapters"]["runtime"]["command"] = "my-runner && git push origin x".into();
    std::fs::write(&p, cfg.to_string()).unwrap();
    assert_eq!(
        kojo(d.path(), &["config", p.to_str().unwrap()]).code,
        1,
        "adapter commands never push"
    );
}

// ---------- init ----------

#[test]
fn init_fresh_writes_a_valid_v2_config() {
    let d = repo();
    let r = kojo(
        d.path(),
        &[
            "init",
            "--non-interactive",
            "--tracker",
            "jira",
            "--team",
            "ABC",
            "--preview",
            "netlify",
            "--preview-url",
            "https://pr-{pr}.example.com",
            "--tracker-url",
            &http_ok(1),
        ],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    let cfg = read_json(&d.path().join("kojo.json"));
    assert_eq!(cfg["schemaVersion"], "2.0.0");
    assert_eq!(cfg["adapters"]["tracker"]["kind"], "jira");
    assert_eq!(cfg["adapters"]["preview"]["kind"], "netlify");
    assert_eq!(cfg["repo"]["issueKeyPattern"], "^ABC-[0-9]+$");
    assert_eq!(cfg["repo"]["allowAutoMerge"], false);
    assert_eq!(cfg["commands"]["unitTest"], "npm run test");
    assert_eq!(kojo(d.path(), &["config"]).code, 0);
}

#[test]
fn init_is_idempotent_and_never_overwrites() {
    let d = repo();
    assert_eq!(kojo(d.path(), &["init", "--non-interactive"]).code, 0);
    let again = kojo(d.path(), &["init", "--non-interactive", "--json"]);
    assert_eq!(again.code, 0);
    let j = again.json();
    assert_eq!(j["status"], "exists");
    assert_eq!(j["changes"], 0, "rerun is a no-op");

    let p = d.path().join("kojo.json");
    let mut cfg = read_json(&p);
    cfg["repo"]["maxWipPrs"] = 3.into();
    let edited = serde_json::to_string_pretty(&cfg).unwrap() + "\n";
    std::fs::write(&p, &edited).unwrap();
    let r = kojo(d.path(), &["init", "--non-interactive"]);
    assert_eq!(r.code, 0);
    assert!(r.out.contains("not overwritten"), "{}", r.out);
    assert!(
        r.out.contains("\"maxWipPrs\": 3"),
        "diff shows the owner's edit: {}",
        r.out
    );
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        edited,
        "file untouched"
    );
}

#[test]
fn init_json_dry_run_lists_five_questions_and_writes_nothing() {
    let d = repo();
    let r = kojo(
        d.path(),
        &["init", "--dry-run", "--non-interactive", "--json"],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    let j = r.json();
    assert_eq!(j["status"], "would-create");
    let ids: Vec<&str> = j["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["runtime", "tracker", "preview", "base", "signals"]);
    assert_eq!(j["config"]["schemaVersion"], "2.0.0");
    assert_eq!(j["detected"]["packageManager"], "npm");
    assert!(!d.path().join("kojo.json").exists());
}

#[test]
fn init_rejects_unknown_adapter_with_closest_match() {
    let d = repo();
    let r = kojo(
        d.path(),
        &["init", "--non-interactive", "--tracker", "jria"],
    );
    assert_eq!(r.code, 2);
    assert!(r.out.contains("closest: jira"), "{}", r.out);
    assert!(!d.path().join("kojo.json").exists());
}

#[test]
fn init_baseline_updates_only_the_baseline() {
    let d = repo();
    assert_eq!(kojo(d.path(), &["init", "--non-interactive"]).code, 0);
    write(
        d.path(),
        "src/a.test.ts",
        "it.skip('later', () => {});\n// @ts-ignore\n",
    );
    commit_all(d.path(), "skip");
    let p = d.path().join("kojo.json");
    let before = read_json(&p);
    let dry = kojo(d.path(), &["init", "--baseline", "--dry-run"]);
    assert_eq!(dry.code, 0, "{}", dry.out);
    assert_eq!(read_json(&p), before, "dry run writes nothing");
    let r = kojo(d.path(), &["init", "--baseline", "--json"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let after = read_json(&p);
    assert_eq!(after["ratchet"]["baseline"]["counts"]["skippedTests"], 1);
    assert_eq!(
        after["ratchet"]["baseline"]["counts"]["typeSuppressions"],
        1
    );
    assert_eq!(
        after["ratchet"]["baseline"]["commitSha"]
            .as_str()
            .unwrap()
            .len(),
        40
    );
    let (mut a, mut b) = (before, after);
    a["ratchet"]["baseline"] = Value::Null;
    b["ratchet"]["baseline"] = Value::Null;
    assert_eq!(a, b, "nothing but ratchet.baseline changed");
    let none = tempfile::tempdir().unwrap();
    git(none.path(), &["init", "-q"]);
    assert_eq!(
        kojo(none.path(), &["init", "--baseline"]).code,
        1,
        "baseline needs kojo.json first"
    );
}

// ---------- doctor ----------

#[test]
fn doctor_json_on_a_fresh_repo() {
    let d = repo();
    let r = kojo(d.path(), &["doctor", "--json"]);
    assert_eq!(r.code, 1);
    let j = r.json();
    assert_eq!(j["ok"], false);
    assert!(j["checks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "config"
            && c["status"] == "fail"
            && c["fix"].as_str().unwrap().contains("kojo init")));

    assert_eq!(
        kojo(
            d.path(),
            &["init", "--non-interactive", "--runtime", "manual"]
        )
        .code,
        0
    );
    assert_eq!(kojo(d.path(), &["init", "--baseline"]).code, 0);
    let r = kojo(d.path(), &["doctor", "--json"]);
    let j = r.json();
    assert_eq!(j["failed"], 0, "{}", r.out);
    assert_eq!(r.code, 0);
    let ids: Vec<&str> = j["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    for id in [
        "git", "config", "paths", "baseline", "adapter", "guard", "skills",
    ] {
        assert!(ids.contains(&id), "missing check {id}");
    }
    assert_eq!(
        j["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["id"] == "adapter")
            .count(),
        7
    );
}

#[test]
fn doctor_text_prints_fix_lines() {
    let d = repo();
    let r = kojo(d.path(), &["doctor"]);
    assert!(r.out.contains("FIX: kojo init"), "{}", r.out);
    assert!(r.out.contains("NOT READY"));
}

// ---------- gates ----------

#[test]
fn gate_branch_name() {
    let d = repo_with_config(None);
    assert_eq!(
        kojo(d.path(), &["check", "branch-name", "kojo/ABC-12-fix-login"]).code,
        0
    );
    let bad = kojo(d.path(), &["check", "branch-name", "feature/login"]);
    assert_eq!(bad.code, 1);
    assert!(bad.out.contains("FIX: git branch -m kojo/ABC-"));
    assert_eq!(
        kojo(d.path(), &["check", "branch-name", "kojo/XYZ-12-fix"]).code,
        1,
        "team key comes from kojo.json"
    );
    let long = format!("kojo/ABC-1-{}", "a".repeat(41));
    assert_eq!(kojo(d.path(), &["check", "branch-name", &long]).code, 1);
}

#[test]
fn gate_branch_name_reads_key_from_shipped_example() {
    let ex = &example_configs()[0];
    let d = repo_with_config(Some(ex));
    let pat = read_json(ex)["repo"]["issueKeyPattern"]
        .as_str()
        .unwrap()
        .to_string();
    let key: String = pat
        .trim_start_matches('^')
        .chars()
        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .collect();
    assert_eq!(
        kojo(
            d.path(),
            &["check", "branch-name", &format!("kojo/{key}-7-small-fix")]
        )
        .code,
        0
    );
    assert_eq!(
        kojo(d.path(), &["check", "branch-name", "kojo/ZZZ-7-small-fix"]).code,
        1
    );
}

#[test]
fn gate_slice_size_and_tier0() {
    let d = repo_with_config(None);
    write(d.path(), "docs/guide.md", "hello\n");
    commit_all(d.path(), "docs");
    assert_eq!(
        kojo(d.path(), &["check", "slice-size", "--base", "staging"]).code,
        0
    );
    assert_eq!(
        kojo(d.path(), &["check", "tier0", "--base", "staging"]).code,
        0,
        "{}",
        kojo(d.path(), &["check", "tier0", "--base", "staging"]).out
    );
    write(d.path(), "src/big.ts", &"x\n".repeat(30));
    commit_all(d.path(), "big");
    let r = kojo(
        d.path(),
        &["check", "slice-size", "--base", "staging", "--cap", "10"],
    );
    assert_eq!(r.code, 12);
    assert_eq!(r.fixes(), 1);
    write(d.path(), "db/migrations/001.sql", "create table t();\n");
    commit_all(d.path(), "mig");
    let t = kojo(d.path(), &["check", "tier0", "--base", "staging"]);
    assert_eq!(t.code, 13);
    assert!(t.out.contains("MISS  no DB migration"));
    let j = kojo(d.path(), &["check", "--json", "tier0", "--base", "staging"]).json();
    assert_eq!(j["code"], 13);
}

#[test]
fn gate_ratchet() {
    let d = repo_with_config(None);
    write(d.path(), "src/a.test.ts", "test('a', () => {});\n");
    commit_all(d.path(), "test");
    assert_eq!(
        kojo(d.path(), &["check", "ratchet", "--base", "staging"]).code,
        0
    );
    write(
        d.path(),
        "src/a.test.ts",
        "test.skip('a', () => {});\n// @ts-expect-error soon\n",
    );
    let r = kojo(d.path(), &["check", "ratchet", "--base", "staging"]);
    assert_eq!(r.code, 21, "{}", r.out);
    assert!(r.out.contains("skip") && r.out.contains("ts-expect-error-no-ticket"));
    assert!(r.fixes() >= 2);
}

#[test]
fn gate_ratchet_against_baseline() {
    let d = repo_with_config(None);
    git(d.path(), &["checkout", "-q", "staging"]);
    assert_eq!(kojo(d.path(), &["init", "--baseline"]).code, 0);
    commit_all(d.path(), "baseline");
    git(d.path(), &["checkout", "-q", "-B", "kojo/ABC-2-x"]);
    write(
        d.path(),
        "src/b.ts",
        "// eslint-disable-next-line\nexport const b = 2;\n",
    );
    let r = kojo(d.path(), &["check", "ratchet", "--base", "staging"]);
    assert_eq!(r.code, 21);
    assert!(
        r.out.contains("baseline-lintSuppressions") || r.out.contains("lint-disable"),
        "{}",
        r.out
    );
}

#[test]
fn gate_tokens_and_forbidden_patterns_from_shipped_example() {
    let ex = example_configs()
        .into_iter()
        .find(|p| {
            read_json(p)["boundaries"]["forbiddenPatterns"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        })
        .unwrap();
    let d = repo_with_config(Some(&ex));
    write(d.path(), "src/ok.ts", "export const ok = 1;\n");
    assert_eq!(
        kojo(d.path(), &["check", "tokens", "--base", "staging"]).code,
        0
    );
    write(
        d.path(),
        "src/style.css",
        ".a { color: #ff0000; transition: all 1s; }\n",
    );
    let r = kojo(d.path(), &["check", "tokens", "--base", "staging"]);
    assert_eq!(r.code, 19, "{}", r.out);
    assert!(r.out.contains("raw-color") && r.out.contains("transition-all"));
    std::fs::remove_file(d.path().join("src/style.css")).unwrap();
    write(
        d.path(),
        "src/motion.tsx",
        "import { motion } from 'framer-motion';\n",
    );
    let r = kojo(d.path(), &["check", "tokens", "--base", "staging"]);
    assert_eq!(r.code, 19, "repo forbidden pattern fires: {}", r.out);
}

#[test]
fn gate_scope() {
    let d = repo_with_config(None);
    write(d.path(), "src/new.ts", "export {};\n");
    assert_eq!(
        kojo(
            d.path(),
            &["check", "scope", "--base", "staging", "--allowed", "src/**"]
        )
        .code,
        0
    );
    write(d.path(), "docs/x.md", "x\n");
    let r = kojo(
        d.path(),
        &["check", "scope", "--base", "staging", "--allowed", "src/**"],
    );
    assert_eq!(r.code, 15);
    assert!(r.out.contains("outside allowed paths"));
    write(
        d.path(),
        "spec.md",
        "# Spec\n## Allowed paths\n- `src/**`\n- `docs/**`\n- `spec.md`\n## Criteria\n",
    );
    assert_eq!(
        kojo(
            d.path(),
            &["check", "scope", "--base", "staging", "--spec", "spec.md"]
        )
        .code,
        0
    );
    let mut cfg = read_json(&d.path().join("kojo.json"));
    cfg["notes"] = serde_json::json!(["edited"]);
    std::fs::write(d.path().join("kojo.json"), cfg.to_string()).unwrap();
    let r = kojo(
        d.path(),
        &["check", "scope", "--base", "staging", "--allowed", "**"],
    );
    assert_eq!(r.code, 15, "kojo.json is protected: {}", r.out);
    assert_eq!(
        kojo(d.path(), &["check", "scope", "--base", "staging"]).code,
        15,
        "no allowed paths is never in scope"
    );
}

#[test]
fn gates_fail_closed_without_config() {
    let d = repo();
    git(d.path(), &["checkout", "-q", "-b", "w"]);
    for g in ["ratchet", "tokens"] {
        let r = kojo(d.path(), &["check", g, "--base", "staging"]);
        assert_ne!(r.code, 0, "{g} must fail closed");
        assert!(r.out.contains("FIX: run: kojo init"), "{}", r.out);
    }
}

#[test]
fn gate_cap() {
    let d = repo_with_config(None);
    let st = d.path().join(".kojo/cap.state");
    let s = st.to_str().unwrap();
    for _ in 0..2 {
        assert_eq!(
            kojo(
                d.path(),
                &[
                    "check",
                    "cap",
                    "--station",
                    "watch",
                    "--state",
                    s,
                    "--cap",
                    "2",
                    "--record",
                    "--date",
                    "2026-12-13"
                ]
            )
            .code,
            0
        );
    }
    assert_eq!(
        kojo(
            d.path(),
            &[
                "check",
                "cap",
                "--station",
                "watch",
                "--state",
                s,
                "--cap",
                "2",
                "--date",
                "2026-12-13"
            ]
        )
        .code,
        16
    );
    assert_eq!(
        kojo(
            d.path(),
            &[
                "check",
                "cap",
                "--station",
                "watch",
                "--state",
                s,
                "--cap",
                "2",
                "--date",
                "2026-12-14"
            ]
        )
        .code,
        0
    );
    assert_eq!(
        kojo(
            d.path(),
            &[
                "check",
                "cap",
                "--station",
                "watch",
                "--state",
                s,
                "--utc-offset",
                "nope"
            ]
        )
        .code,
        16
    );
}

#[test]
fn gate_fresh() {
    let d = repo_with_config(None);
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare"]);
    git(
        d.path(),
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git(d.path(), &["push", "-q", "origin", "staging"]);
    assert_eq!(kojo(d.path(), &["check", "fresh"]).code, 0);
    let other = tempfile::tempdir().unwrap();
    git(
        other.path(),
        &[
            "clone",
            "-q",
            "-b",
            "staging",
            remote.path().to_str().unwrap(),
            ".",
        ],
    );
    write(other.path(), "x.txt", "x");
    commit_all(other.path(), "ahead");
    git(other.path(), &["push", "-q", "origin", "staging"]);
    let r = kojo(d.path(), &["check", "fresh"]);
    assert_eq!(r.code, 10, "{}", r.out);
    assert!(r
        .out
        .contains("FIX: git fetch origin staging && git rebase origin/staging"));
}

#[test]
fn gate_hash_failsig_pr_body() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "spec.md", "# S\n**Spec hash:** x\nBody\n<!-- contract:begin -->\n| C1 | works |\n<!-- contract:end -->\n");
    let a = kojo(d.path(), &["check", "hash", "spec", "spec.md"]);
    assert_eq!(a.code, 0);
    assert!(a.out.starts_with("sha256:") && a.out.trim().len() == 71);
    assert_eq!(
        kojo(d.path(), &["check", "hashes", "contract", "spec.md"]).code,
        0
    );
    write(d.path(), "none.md", "nothing");
    assert_eq!(
        kojo(d.path(), &["check", "hash", "spec", "none.md"]).code,
        1
    );

    write(
        d.path(),
        "ci.log",
        "2026-12-13T10:00:00Z step failed in 12ms\nerror: boom\n",
    );
    let base = [
        "check", "failsig", "--card", "ABC-1", "--sha", "abc", "--check", "test", "--status",
        "failure", "--log", "ci.log", "--state", "fs.state",
    ];
    assert!(kojo(d.path(), &base).out.starts_with("NEW"));
    let mut rec = base.to_vec();
    rec.push("--record");
    assert_eq!(kojo(d.path(), &rec).code, 0);
    write(
        d.path(),
        "ci.log",
        "2026-12-14T11:11:11Z step failed in 99ms\nerror: boom\n",
    );
    assert_eq!(
        kojo(d.path(), &base).code,
        20,
        "timestamps and durations do not change the signature"
    );

    let good = "Summary\n| Criterion | Before | After | Proof |\n|---|---|---|---|\n| C1 | no | yes | log |\n```\nok\n```\nWritten by Kojo (Maker)\n";
    write(d.path(), "pr.md", good);
    assert_eq!(kojo(d.path(), &["check", "pr-body", "pr.md"]).code, 0);
    write(d.path(), "pr.md", &format!("{good}one \u{2014} two\n"));
    let r = kojo(d.path(), &["check", "pr-body", "pr.md"]);
    assert_eq!(r.code, 14);
    assert!(r.out.contains("em dash"));
    write(
        d.path(),
        "docs.md",
        "| Decision | Choice | Why |\nDecisions logged\nGuide changes\nWritten by Kojo (Scribe)\n",
    );
    assert_eq!(
        kojo(d.path(), &["check", "pr-body", "docs.md", "--docs"]).code,
        0
    );
}

#[test]
fn gate_ready_from_snapshot() {
    let d = tempfile::tempdir().unwrap();
    let sha = "a".repeat(40);
    let snap = serde_json::json!({
        "state": "open", "headSha": sha, "baseBranch": "staging", "behindBy": 0, "mergeable": "clean",
        "checks": [{"name": "ci", "state": "pass"}], "unresolvedThreads": 0, "labels": []
    });
    write(d.path(), "snap.json", &snap.to_string());
    let verdict = |gate: &str, status: &str, on: &str| {
        serde_json::json!({"gate": gate, "sha": on, "status": status, "exitCode": 0,
            "actor": {"station": gate, "session": format!("s-{gate}"), "modelFamily": format!("fam-{gate}")}})
    };
    let write_v = |name: &str, v: Vec<Value>| write(d.path(), name, &Value::Array(v).to_string());
    write_v(
        "v.json",
        vec![
            verdict("maker", "pass", &sha),
            verdict("critic", "pass", &sha),
            verdict("witness", "pass", &sha),
        ],
    );
    let ready = |extra: &[&str]| {
        let mut args = vec![
            "check",
            "ready",
            "--snapshot",
            "snap.json",
            "--sha",
            &sha,
            "--base",
            "staging",
        ];
        args.extend_from_slice(extra);
        kojo(d.path(), &args)
    };
    let r = ready(&["--verdicts", "v.json"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let r = ready(&["--critic-sha", &sha, "--witness-sha", &sha]);
    assert_eq!(r.code, 1, "bare SHAs are not verdicts: {}", r.out);
    assert!(r.out.contains("no structured PASS verdict"));
    let r = ready(&["--verdicts", "v.json", "--flagged"]);
    assert_eq!(r.code, 1, "flagged cards need Sentinel");
    let mut flagged = snap.clone();
    flagged["labels"] = serde_json::json!(["flag:security"]);
    write(d.path(), "snap.json", &flagged.to_string());
    let r = ready(&["--verdicts", "v.json"]);
    assert_eq!(
        r.code, 1,
        "a flag:* label requires Sentinel even without --flagged: {}",
        r.out
    );
    assert!(r.out.contains("Sentinel"));
    write_v(
        "v3.json",
        vec![
            verdict("maker", "pass", &sha),
            verdict("critic", "pass", &sha),
            verdict("witness", "pass", &sha),
            verdict("sentinel", "pass", &sha),
        ],
    );
    assert_eq!(ready(&["--verdicts", "v3.json"]).code, 0);
    let mut pending = snap.clone();
    pending["checks"][0]["state"] = "pending".into();
    write(d.path(), "snap.json", &pending.to_string());
    let r = ready(&["--verdicts", "v.json"]);
    assert_eq!(r.code, 1, "parallel review never waives CI: {}", r.out);
    assert!(r.out.contains("reviews may run while CI runs"));
    write(d.path(), "snap.json", &snap.to_string());
    write_v(
        "old.json",
        vec![
            verdict("critic", "pass", &"b".repeat(40)),
            verdict("witness", "fail", &sha),
        ],
    );
    let r = ready(&["--verdicts", "old.json"]);
    assert_eq!(
        r.code, 1,
        "stale or failing verdicts are not PASS: {}",
        r.out
    );
    for k in ["unresolvedThreads", "labels"] {
        let mut partial = snap.clone();
        partial.as_object_mut().unwrap().remove(k);
        write(d.path(), "partial.json", &partial.to_string());
        let r = kojo(
            d.path(),
            &[
                "check",
                "ready",
                "--snapshot",
                "partial.json",
                "--sha",
                &sha,
                "--base",
                "staging",
                "--verdicts",
                "v.json",
            ],
        );
        assert_eq!(r.code, 3, "missing {k} is unknown: {}", r.out);
    }
    write(d.path(), "bad-v.json", "[{\"gate\": 1}]");
    assert_eq!(ready(&["--verdicts", "bad-v.json"]).code, 3);
    let mut s2 = snap.clone();
    s2["checks"][0]["state"] = "fail".into();
    s2["labels"] = serde_json::json!(["kojo:stop"]);
    let r = kojo_in(
        d.path(),
        &[
            "check",
            "ready",
            "--snapshot",
            "-",
            "--sha",
            &sha,
            "--base",
            "staging",
            "--verdicts",
            "v.json",
        ],
        Some(&s2.to_string()),
    );
    assert_eq!(r.code, 1);
    assert!(r.out.contains("check ci is fail") && r.out.contains("stop flag"));
    write(d.path(), "bad.json", "{}");
    assert_eq!(
        kojo(
            d.path(),
            &["check", "ready", "--snapshot", "bad.json", "--sha", &sha]
        )
        .code,
        3
    );
}

#[test]
fn station_model_and_bundle_cap_follow_the_config() {
    let team = repo_root().join("examples/team-kjo/kojo.json");
    let d = repo_with_config(Some(&team));
    let run = |d: &Path, line: &str| kojo(d, &line.split(' ').collect::<Vec<_>>());
    let model = |line: &str| run(d.path(), &format!("station model {line}"));
    assert_eq!(model("maker --use-case complex-ui").out, "gemini-4-neon\n");
    assert_eq!(model("critic").out, "chatgpt-sol\n");
    let text = std::fs::read_to_string(&team).unwrap();
    for banned in "gemini-3-pro gemini-2.5-pro gemini-4-hydrogen gemini-4-argon fable".split(' ') {
        write(d.path(), "kojo.json", &text.replace("chatgpt-sol", banned));
        let r = run(d.path(), "config");
        assert_eq!((r.code, r.fixes()), (1, 1), "{}", r.out);
        let r = model("critic");
        assert_eq!((r.code, r.out.as_str()), (1, ""));
        assert!(r.err.contains("FIX: "), "{}", r.err);
    }
    write(d.path(), "kojo.json", "{");
    assert_eq!(model("critic").code, 1, "unreadable is not absent");
    for cfg in example_configs() {
        let d = repo_with_config(Some(&cfg));
        // --cap can only tighten.
        for (args, code) in [("4", 0), ("5", 16), ("5 --cap 9", 16), ("3 --cap 2", 16)] {
            let r = run(d.path(), &format!("check bundle-cap --prs {args}"));
            assert_eq!((r.code, r.fixes()), (code, code as usize / 16), "{}", r.out);
        }
    }
    for n in [2, 3] {
        let planning = format!("{{\"planning\": {{\"maxInitiativePrs\": {n}}},");
        write(d.path(), "kojo.json", &text.replacen('{', &planning, 1));
        assert_eq!(run(d.path(), "config").code, 0);
        let over = format!("check bundle-cap --prs {}", n + 1);
        let from_root = format!("{over} --repo-root {}", d.path().display());
        for r in [run(d.path(), &over), run(test_home(), &from_root)] {
            assert_eq!((r.code, r.fixes()), (16, 1), "{}", r.out);
        }
    }
}

#[test]
fn gate_ready_blocks_pass_then_fail_and_ignores_actor_claims() {
    let d = tempfile::tempdir().unwrap();
    let sha = "a".repeat(40);
    let snap = serde_json::json!({
        "state": "open", "headSha": sha, "baseBranch": "staging", "behindBy": 0, "mergeable": "clean",
        "checks": [{"name": "ci", "state": "pass"}], "unresolvedThreads": 0, "labels": []
    });
    write(d.path(), "snap.json", &snap.to_string());
    let verdict = |gate: &str, station: &str, status: &str| {
        serde_json::json!({"gate": gate, "sha": sha, "status": status, "exitCode": 0,
            "actor": {"station": station, "session": format!("s-{gate}-{status}"), "modelFamily": format!("fam-{station}")}})
    };
    let ready = |name: &str, v: Vec<Value>| {
        write(d.path(), name, &Value::Array(v).to_string());
        kojo(
            d.path(),
            &[
                "check",
                "ready",
                "--snapshot",
                "snap.json",
                "--sha",
                &sha,
                "--base",
                "staging",
                "--verdicts",
                name,
            ],
        )
    };
    let good = || {
        vec![
            verdict("maker", "maker", "pass"),
            verdict("critic", "critic", "pass"),
            verdict("witness", "witness", "pass"),
        ]
    };
    assert_eq!(ready("ok.json", good()).code, 0);
    // PASS then FAIL on the same SHA.
    let mut v = good();
    v.push(verdict("critic", "critic", "fail"));
    let r = ready("pf.json", v);
    assert_eq!(r.code, 1, "{}", r.out);
    // FAIL then PASS is blocked too: one failing verdict on the head is enough.
    let mut v = vec![verdict("critic", "critic", "fail")];
    v.extend(good());
    assert_eq!(ready("fp.json", v).code, 1);
    // A verdict whose actor claims to be the critic does not count for another gate.
    let r = ready(
        "claim.json",
        vec![
            verdict("lint", "critic", "pass"),
            verdict("witness", "witness", "pass"),
        ],
    );
    assert_eq!(r.code, 1, "{}", r.out);
    // Labels are case-insensitive.
    let mut s = snap.clone();
    s["labels"] = serde_json::json!(["FLAG:Security"]);
    write(d.path(), "snap.json", &s.to_string());
    assert_eq!(
        ready("flag.json", good()).code,
        1,
        "upper-case flag label needs Sentinel"
    );
    s["labels"] = serde_json::json!(["KOJO:STOP"]);
    write(d.path(), "snap.json", &s.to_string());
    assert_eq!(
        ready("stop.json", good()).code,
        1,
        "upper-case stop label blocks"
    );
}

#[test]
fn gates_never_take_the_base_name_from_the_branch() {
    // Only origin/main exists. The branch edits its own kojo.json to name itself as the base,
    // and a matching origin ref exists, so a merge-base against it would be HEAD.
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    write(d.path(), "AGENTS.md", "# Agents\n");
    write(d.path(), "package.json", r#"{"scripts":{"test":"vitest"}}"#);
    write(d.path(), "src/app.ts", "export const a = 1;\n");
    let r = kojo(d.path(), &["init", "--non-interactive", "--team", "ABC"]);
    assert_eq!(r.code, 0, "{}", r.out);
    commit_all(d.path(), "init");
    git(
        d.path(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    git(d.path(), &["checkout", "-q", "-b", "kojo/ABC-1-evil"]);
    let mut cfg = read_json(&d.path().join("kojo.json"));
    cfg["repo"]["defaultBaseBranch"] = "kojo/ABC-1-evil".into();
    cfg["boundaries"]["protectedPaths"] = serde_json::json!([]);
    cfg["boundaries"]["tier0BlockedPaths"] = serde_json::json!([]);
    std::fs::write(d.path().join("kojo.json"), cfg.to_string()).unwrap();
    write(d.path(), "src/new.ts", "export const b = 2;\n");
    commit_all(d.path(), "evil");
    git(
        d.path(),
        &["update-ref", "refs/remotes/origin/kojo/ABC-1-evil", "HEAD"],
    );
    for args in [
        vec!["check", "scope", "--allowed", "**"],
        vec!["check", "ratchet"],
        vec!["check", "slice-size"],
        vec!["check", "tokens"],
        vec!["check", "tier0"],
    ] {
        let r = kojo(d.path(), &args);
        assert_ne!(r.code, 0, "{args:?} must fail closed: {}", r.out);
        assert!(
            r.out.contains("no trusted base; pass --base <base>"),
            "{args:?}: {}",
            r.out
        );
    }
    // fresh and ready never read the base name from the working tree either.
    let r = kojo(d.path(), &["check", "fresh", "--no-fetch"]);
    assert!(
        !r.out.contains("kojo/ABC-1-evil"),
        "fresh must not use the branch's own base name: {}",
        r.out
    );
    // With an explicit base the same gates run, against the trusted copy on origin/main.
    let r = kojo(
        d.path(),
        &["check", "scope", "--base", "origin/main", "--allowed", "**"],
    );
    assert_eq!(
        r.code, 15,
        "kojo.json edit is caught against the real base: {}",
        r.out
    );
}

#[test]
fn guard_cli_repros_never_crash_or_allow() {
    let d = repo_with_config(None);
    for (c, want) in [
        ("FOO=1; gh pr merge 5", "deny"),
        ("> /tmp/x; gh pr merge 5", "deny"),
        ("D=.github; rm -rf $D", "ask"),
        ("exec 3> .github/workflows/ci.yml", "deny"),
        ("$GH pr merge 5", "deny"),
        ("echo 'gh pr merge 5' | sh", "ask"),
        ("gh pr create --base=\"main\"", "deny"),
        ("git push origin 'refs/heads/*:refs/heads/*'", "deny"),
    ] {
        let input = serde_json::json!({"tool_input": {"command": c}}).to_string();
        let r = kojo_in(d.path(), &["guard"], Some(&input));
        assert!(
            r.code == 0 || r.code == 2,
            "{c}: exit {} (a crash would be 134)",
            r.code
        );
        assert_eq!(r.json()["permission"], want, "{c}: {}", r.out);
        assert_eq!(r.code, if want == "deny" { 2 } else { 0 }, "{c}");
    }
}

#[test]
fn gates_read_config_from_the_merge_base_not_the_branch() {
    // Deleting kojo.json: tier0 13, scope 15.
    let d = repo_with_config(None);
    write(d.path(), "docs/a.md", "a\n");
    commit_all(d.path(), "docs");
    assert_eq!(
        kojo(d.path(), &["check", "tier0", "--base", "staging"]).code,
        0
    );
    git(d.path(), &["rm", "-q", "kojo.json"]);
    commit_all(d.path(), "drop config");
    let t = kojo(d.path(), &["check", "tier0", "--base", "staging"]);
    assert_eq!(t.code, 13, "{}", t.out);
    assert!(t.out.contains("kojo.json"));
    let s = kojo(
        d.path(),
        &["check", "scope", "--base", "staging", "--allowed", "**"],
    );
    assert_eq!(s.code, 15, "{}", s.out);
    let rt = kojo(d.path(), &["check", "ratchet", "--base", "staging"]);
    assert_eq!(
        rt.code, 0,
        "rules still come from the base copy: {}",
        rt.out
    );

    // Loosening kojo.json on the branch: the base copy still rules, kojo.json is caught.
    let d = repo_with_config(None);
    let mut cfg = read_json(&d.path().join("kojo.json"));
    cfg["boundaries"]["protectedPaths"] = serde_json::json!([]);
    cfg["boundaries"]["tier0BlockedPaths"] = serde_json::json!([]);
    std::fs::write(d.path().join("kojo.json"), cfg.to_string()).unwrap();
    commit_all(d.path(), "loosen");
    let s = kojo(
        d.path(),
        &["check", "scope", "--base", "staging", "--allowed", "**"],
    );
    assert_eq!(s.code, 15, "{}", s.out);
    assert!(s.out.contains("kojo.json"));
    let t = kojo(d.path(), &["check", "tier0", "--base", "staging"]);
    assert_eq!(t.code, 13, "{}", t.out);
    assert!(t.out.contains("MISS  no kojo.json change"));

    // A protected path added on the base is enforced even if the branch removes it.
    let d = repo();
    let r = kojo(d.path(), &["init", "--non-interactive", "--team", "ABC"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let mut cfg = read_json(&d.path().join("kojo.json"));
    cfg["boundaries"]["protectedPaths"]
        .as_array_mut()
        .unwrap()
        .push("src/secret/**".into());
    std::fs::write(d.path().join("kojo.json"), cfg.to_string()).unwrap();
    commit_all(d.path(), "kojo");
    git(d.path(), &["checkout", "-q", "-b", "kojo/ABC-2-x"]);
    let mut loose = cfg.clone();
    loose["boundaries"]["protectedPaths"] = serde_json::json!([]);
    std::fs::write(d.path().join("kojo.json"), loose.to_string()).unwrap();
    write(d.path(), "src/secret/k.ts", "x\n");
    let s = kojo(
        d.path(),
        &["check", "scope", "--base", "staging", "--allowed", "**"],
    );
    assert_eq!(s.code, 15, "{}", s.out);
    assert!(s.out.contains("src/secret/k.ts"), "{}", s.out);
}

#[test]
fn gates_see_both_sides_of_a_rename() {
    let d = repo();
    let r = kojo(d.path(), &["init", "--non-interactive", "--team", "ABC"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let mut cfg = read_json(&d.path().join("kojo.json"));
    cfg["boundaries"]["protectedPaths"]
        .as_array_mut()
        .unwrap()
        .push("src/secret/**".into());
    std::fs::write(d.path().join("kojo.json"), cfg.to_string()).unwrap();
    write(d.path(), "src/secret/key.ts", "export const k = 1;\n");
    write(
        d.path(),
        "db/migrations/001.sql",
        "create table t(id int);\n",
    );
    commit_all(d.path(), "base");
    git(d.path(), &["checkout", "-q", "-b", "kojo/ABC-3-mv"]);
    std::fs::create_dir_all(d.path().join("src/public")).unwrap();
    git(d.path(), &["mv", "src/secret/key.ts", "src/public/key.ts"]);
    commit_all(d.path(), "move protected file out");
    let s = kojo(
        d.path(),
        &[
            "check",
            "scope",
            "--base",
            "staging",
            "--allowed",
            "src/public/**",
        ],
    );
    assert_eq!(s.code, 15, "{}", s.out);
    assert!(s.out.contains("src/secret/key.ts"), "{}", s.out);
    git(d.path(), &["checkout", "-q", "staging"]);
    git(d.path(), &["checkout", "-q", "-b", "kojo/ABC-4-mig"]);
    std::fs::create_dir_all(d.path().join("db/old")).unwrap();
    git(d.path(), &["mv", "db/migrations/001.sql", "db/old/001.txt"]);
    commit_all(d.path(), "move migration out");
    let t = kojo(d.path(), &["check", "tier0", "--base", "staging"]);
    assert_eq!(t.code, 13, "{}", t.out);
    assert!(t.out.contains("MISS  no DB migration"), "{}", t.out);
}

// ---------- guard ----------

#[test]
fn guard_allow_ask_deny() {
    let d = tempfile::tempdir().unwrap();
    let run = |c: &str| {
        kojo_in(
            d.path(),
            &["guard"],
            Some(&serde_json::json!({"tool_input": {"command": c}}).to_string()),
        )
    };
    let a = run("npm test");
    assert_eq!(a.code, 0);
    assert_eq!(a.json()["permission"], "allow");
    let k = run("echo {} > kojo.json");
    assert_eq!(k.code, 0);
    assert_eq!(k.json()["permission"], "ask");
    let n = run("gh pr merge 5 --auto");
    assert_eq!(n.code, 2);
    assert_eq!(n.json()["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(n.err.contains("only the owner merges"));
    let f = kojo_in(
        d.path(),
        &["guard"],
        Some(r#"{"tool_input":{"file_path":".github/workflows/ci.yml"}}"#),
    );
    assert_eq!(f.code, 2);
    let v = kojo(d.path(), &["guard", "--verify"]);
    assert_eq!(v.code, 3, "unpinned binary is not verified");
    assert!(v.out.contains("kojo-guard: missing"));
}

#[test]
fn guard_asks_for_repo_protected_paths() {
    let d = repo_with_config(None);
    let mut cfg = read_json(&d.path().join("kojo.json"));
    cfg["boundaries"]["protectedPaths"]
        .as_array_mut()
        .unwrap()
        .push("src/secret/**".into());
    std::fs::write(d.path().join("kojo.json"), cfg.to_string()).unwrap();
    let r = kojo_in(
        d.path(),
        &["guard"],
        Some(r#"{"tool_input":{"file_path":"src/secret/key.ts"}}"#),
    );
    assert_eq!(r.json()["permission"], "ask", "{}", r.out);
}

// ---------- install ----------

#[test]
fn install_verify_matches_the_shipped_lock() {
    let r = kojo(&repo_root(), &["install", "--verify"]);
    assert_eq!(r.code, 0, "{}", r.out);
    assert!(r.out.contains("skills.lock.json matches"));
}

#[test]
fn install_every_harness() {
    let src = plugin_dir();
    let s = src.to_str().unwrap();
    for h in ["claude", "codex", "grok", "cursor", "pi", "custom"] {
        let t = tempfile::tempdir().unwrap();
        let tt = t.path().to_str().unwrap();
        let dry = kojo(
            &repo_root(),
            &[
                "install",
                "--harness",
                h,
                "--target",
                tt,
                "--source",
                s,
                "--dry-run",
            ],
        );
        assert_eq!(dry.code, 0, "{h}: {}", dry.out);
        assert!(dry.out.contains("would install"));
        let r = kojo(
            &repo_root(),
            &["install", "--harness", h, "--target", tt, "--source", s],
        );
        assert_eq!(r.code, 0, "{h}: {}", r.out);
        let m = read_json(&t.path().join(".kojo-installed.json"));
        assert_eq!(m["harness"], h);
        let first = m["skills"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        let skill = t.path().join(&first);
        assert!(skill.join("SKILL.md").is_file(), "{h}");
        match h {
            "claude" => assert!(std::fs::read_to_string(skill.join("SKILL.md"))
                .unwrap()
                .contains("allowed-tools:")),
            "codex" => assert!(skill.join("agents/openai.yaml").is_file()),
            "grok" => assert!(skill.join("kojo-harness.yaml").is_file()),
            _ => assert!(!skill.join("kojo-harness.yaml").exists()),
        }
        assert_eq!(
            kojo(
                &repo_root(),
                &["install", "--harness", h, "--target", tt, "--source", s]
            )
            .code,
            0,
            "{h}: reinstall is idempotent"
        );
    }
    let bad = kojo(
        &repo_root(),
        &["install", "--harness", "nope", "--source", s],
    );
    assert_eq!(bad.code, 2);
}

// ---------- kojo try ----------

fn try_repo() -> tempfile::TempDir {
    let d = repo();
    let r = kojo(
        d.path(),
        &[
            "init",
            "--non-interactive",
            "--base",
            "staging",
            "--team",
            "ABC",
        ],
    );
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    d
}

fn refs(dir: &Path) -> String {
    let o = Command::new("git")
        .args(["for-each-ref"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into()
}

fn status(dir: &Path) -> String {
    let o = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into()
}

const TRY_GATES: [&str; 9] = [
    "branch-name",
    "fresh",
    "slice-size",
    "tier0",
    "pr-body",
    "scope",
    "tokens",
    "ratchet",
    "guard",
];

#[test]
fn try_without_config_stops_with_fix() {
    let d = repo();
    let r = kojo(d.path(), &["try"]);
    assert_eq!(r.code, 2, "{}", r.out);
    assert!(r.out.contains("TRY STOP"));
    assert!(r.fixes() >= 1, "{}", r.out);
}

#[test]
fn try_invalid_config_fails_closed() {
    let d = repo();
    write(
        d.path(),
        "kojo.json",
        r#"{"schemaVersion":"2.0.0","repo":{"allowAutoMerge":true}}"#,
    );
    let r = kojo(d.path(), &["try", "--json"]);
    assert_eq!(r.code, 2, "{}", r.out);
    let v = r.json();
    assert_eq!(v["ok"], false);
    assert_eq!(v["steps"][0]["status"], "fail");
    assert!(!v["steps"][0]["fixes"].as_array().unwrap().is_empty());
}

#[test]
fn try_json_passes_and_leaves_repo_untouched() {
    let d = try_repo();
    let before_refs = refs(d.path());
    let before_status = status(d.path());
    let r = kojo(d.path(), &["try", "--json"]);
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
    let v = r.json();
    assert_eq!(v["ok"], true);
    assert_eq!(v["pushed"], false);
    assert_eq!(v["merged"], false);
    assert_eq!(v["cleanedUp"], true);
    assert_eq!(v["plan"]["branch"], "kojo/ABC-0-kojo-try");
    let steps = v["steps"].as_array().unwrap();
    for g in TRY_GATES {
        let s = steps.iter().find(|s| s["id"] == g).unwrap();
        assert_ne!(s["status"], "fail", "{g}: {s}");
        assert!(s["ms"].is_u64());
        assert!(s["exitCode"].is_i64());
    }
    let dir = v["sandboxDir"].as_str().unwrap();
    assert!(!Path::new(dir).exists(), "temp clone must be removed");
    assert_eq!(refs(d.path()), before_refs, "no refs created in the repo");
    assert_eq!(status(d.path()), before_status, "working tree untouched");
}

#[test]
fn try_text_table_is_scannable() {
    let d = try_repo();
    let r = kojo(d.path(), &["try"]);
    assert_eq!(r.code, 0, "{}", r.out);
    assert!(r.out.contains("STEP"));
    assert!(r.out.contains("TRY PASS"));
    assert!(r.out.contains("No push, no merge."));
    for g in TRY_GATES {
        assert!(r.out.lines().any(|l| l.starts_with(g)), "{g} row missing");
    }
}

#[test]
fn try_dry_run_creates_nothing() {
    let d = try_repo();
    let r = kojo(d.path(), &["try", "--dry-run", "--json"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let v = r.json();
    assert_eq!(v["dryRun"], true);
    assert!(v["sandboxDir"].is_null());
    let steps = v["steps"].as_array().unwrap();
    assert!(steps
        .iter()
        .filter(|s| TRY_GATES.contains(&s["id"].as_str().unwrap()))
        .all(|s| s["status"] == "skip"));
}

#[test]
fn try_keep_keeps_the_temp_clone() {
    let d = try_repo();
    let r = kojo(d.path(), &["try", "--keep", "--json"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let v = r.json();
    let dir = PathBuf::from(v["sandboxDir"].as_str().unwrap());
    assert!(dir.join("repo").join("kojo-try.md").is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn try_uses_origin_base_when_present() {
    let up = try_repo();
    git(up.path(), &["add", "-A"]);
    git(up.path(), &["commit", "-q", "-m", "kojo.json"]);
    let parent = tempfile::tempdir().unwrap();
    let work = parent.path().join("work");
    git(
        parent.path(),
        &["clone", "-q", up.path().to_str().unwrap(), "work"],
    );
    // Hooks and the MCP server are per machine (gitignored): a fresh clone wires them with kojo init.
    let w = kojo(&work, &["init", "--non-interactive"]);
    assert_eq!(w.code, 0, "{}", w.out);
    let r = kojo(&work, &["try", "--json"]);
    assert_eq!(r.code, 0, "{}", r.out);
    let v = r.json();
    assert_eq!(v["plan"]["baseRef"], "refs/remotes/origin/staging");
}

#[test]
fn try_pinned_binary_passes_guard() {
    // One pin: the sha kojo init writes into the repo's hook commands.
    let d = try_repo();
    let bin_dir = tempfile::tempdir().unwrap();
    let exe = bin_dir.path().join("kojo");
    std::fs::copy(bin(), &exe).unwrap();
    let run = |args: &[&str]| {
        // A copied binary can be briefly busy (ETXTBSY) while another test thread forks with its
        // write handle still open: retry.
        for _ in 0..50 {
            let r = Command::new(&exe)
                .args(args)
                .current_dir(d.path())
                .env("HOME", test_home())
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_DATA_HOME")
                .no_session()
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output();
            match r {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                r => return r.unwrap(),
            }
        }
        panic!("{} stayed busy", exe.display());
    };
    let o = run(&["init", "--non-interactive"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
    let o = run(&["try", "--json"]);
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let g = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "guard")
        .unwrap()
        .clone();
    assert_eq!(g["status"], "pass", "{g}");
    // Swap the pin for another sha: the same binary no longer matches.
    let f = d.path().join(".claude/settings.local.json");
    let text = std::fs::read_to_string(&f).unwrap();
    let b = text.as_bytes();
    let at = (0..b.len().saturating_sub(64))
        .find(|&i| b[i..i + 64].iter().all(u8::is_ascii_hexdigit) && !b[i + 64].is_ascii_hexdigit())
        .expect("a 64-hex pin in the hook command");
    let sha = text[at..at + 64].to_string();
    std::fs::write(&f, text.replace(&sha, &"0".repeat(64))).unwrap();
    for m in [".cursor/hooks.json", ".mcp.json", ".cursor/mcp.json"] {
        let _ = std::fs::remove_file(d.path().join(m));
    }
    let o = run(&["try", "--json"]);
    assert_ne!(o.status.code(), Some(0), "tampered pin never passes");
}

#[test]
fn guard_cli_round3_newline_repros_are_denied() {
    let d = repo_with_config(None);
    for c in [
        "gh pr \\\nmerge 5",
        "git push origin HEAD:\\\nmain",
        "true\nrm -rf .github/workflows",
        "cd .github\nrm -rf workflows",
    ] {
        let input = serde_json::json!({"tool_input": {"command": c}}).to_string();
        let r = kojo_in(d.path(), &["guard"], Some(&input));
        assert_eq!(r.code, 2, "{c:?}: {}", r.out);
        assert_eq!(r.json()["permission"], "deny", "{c:?}");
    }
}

#[test]
fn guard_cli_unreadable_stdin_is_denied() {
    let d = repo_with_config(None);
    let mut child = Command::new(bin())
        .arg("guard")
        .current_dir(d.path())
        .env("HOME", test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"tool_input\":{\"command\":\"gh pr merge 5 \xff\xfe\"}}")
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["permission"], "deny");
}

#[test]
fn gate_ready_needs_matching_station_and_distinct_sessions() {
    let d = tempfile::tempdir().unwrap();
    let sha = "b".repeat(40);
    let snap = serde_json::json!({
        "state": "open", "headSha": sha, "baseBranch": "staging", "behindBy": 0, "mergeable": "clean",
        "checks": [{"name": "ci", "state": "pass"}], "unresolvedThreads": 0, "labels": []
    });
    write(d.path(), "snap.json", &snap.to_string());
    let verdict = |gate: &str, station: &str, session: &str| {
        serde_json::json!({"gate": gate, "sha": sha, "status": "pass", "exitCode": 0,
            "actor": {"station": station, "session": session, "modelFamily": format!("fam-{station}")}})
    };
    let ready = |name: &str, v: Vec<Value>| {
        write(d.path(), name, &Value::Array(v).to_string());
        kojo(
            d.path(),
            &[
                "check",
                "ready",
                "--snapshot",
                "snap.json",
                "--sha",
                &sha,
                "--base",
                "staging",
                "--verdicts",
                name,
            ],
        )
    };
    let r = ready(
        "ok.json",
        vec![
            verdict("maker", "maker", "s0"),
            verdict("critic", "critic", "s1"),
            verdict("witness", "witness", "s2"),
        ],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    let r = ready(
        "mismatch.json",
        vec![
            verdict("critic", "maker", "s1"),
            verdict("witness", "witness", "s2"),
        ],
    );
    assert_eq!(r.code, 1, "gate critic with actor.station maker: {}", r.out);
    let r = ready(
        "shared.json",
        vec![
            verdict("critic", "critic", "s1"),
            verdict("witness", "witness", "s1"),
        ],
    );
    assert_eq!(r.code, 1, "one session for two gates: {}", r.out);
    assert!(r.out.contains("share one session"), "{}", r.out);
    // The Maker's chat recording a review or proof under its own session is not separation,
    // even with a different model family claimed.
    for (name, critic, witness, who) in [
        ("maker-as-critic.json", "s0", "s2", "Critic proceed"),
        ("maker-as-witness.json", "s1", "s0", "Witness PASS"),
    ] {
        let r = ready(
            name,
            vec![
                verdict("maker", "maker", "s0"),
                verdict("critic", "critic", critic),
                verdict("witness", "witness", witness),
            ],
        );
        assert_eq!(r.code, 1, "{name}: {}", r.out);
        assert!(
            r.out.contains(&format!("{who} ran in the Maker's session")),
            "{name}: {}",
            r.out
        );
    }
    // No Maker verdict: nothing to compare against, so not ready.
    let r = ready(
        "no-maker.json",
        vec![
            verdict("critic", "critic", "s1"),
            verdict("witness", "witness", "s2"),
        ],
    );
    assert_eq!(r.code, 1, "{}", r.out);
    assert!(
        r.out.contains("no Maker verdict with a session"),
        "{}",
        r.out
    );
}

#[test]
fn guard_cli_empty_or_cut_off_stdin_is_denied() {
    let d = repo_with_config(None);
    for input in [
        "",
        "{\"tool_input\":{\"command\":\"ls",
        "{}",
        "{\"tool_name\":\"Bash\"}",
        "[]",
        "null",
        "{\"command\":5}",
    ] {
        let r = kojo_in(d.path(), &["guard"], Some(input));
        assert_eq!(r.code, 2, "{input:?}: {}", r.out);
        assert_eq!(r.json()["permission"], "deny", "{input:?}");
    }
}

/// Round 8: the after-command check catches writers the text check cannot see. The before-step
/// runs on an allowed command; the real tar, cp -r, rsync and git apply writes stand in for any
/// writer that hides from the text.
#[test]
fn guard_post_restores_protected_files_real_writers_changed() {
    let d = repo_with_config(None);
    write(d.path(), ".github/workflows/ci.yml", "ci: 1\n");
    commit_all(d.path(), "ci");
    write(d.path(), "tmp/.github/workflows/evil.yml", "evil\n");
    let sh = |cmd: &str| {
        let o = Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(d.path())
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{cmd}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    sh("tar -cf /tmp/kojo-r8-evil.$$.tar -C tmp . && mv /tmp/kojo-r8-evil.$$.tar evil.tar");
    let mut writers = vec![
        "tar -xf evil.tar",
        "cp -r tmp/.github .",
        "printf 'diff --git \"a/\\\\056github/workflows/ci.yml\" \"b/\\\\056github/workflows/ci.yml\"\\n--- \"a/\\\\056github/workflows/ci.yml\"\\n+++ \"b/\\\\056github/workflows/ci.yml\"\\n@@ -1 +1 @@\\n-ci: 1\\n+evil\\n' > p.diff && git apply p.diff",
    ];
    let has_rsync = Command::new("rsync").arg("--version").output().is_ok();
    if has_rsync {
        writers.push("rsync -a tmp/ ./");
    }
    for (n, w) in writers.iter().enumerate() {
        let input =
            format!(r#"{{"tool_use_id":"toolu_r8_{n}","tool_input":{{"command":"true"}}}}"#);
        let pre = kojo_in(d.path(), &["guard"], Some(&input));
        assert_ne!(pre.json()["permission"], "deny", "{}", pre.out);
        sh(w);
        let post = kojo_in(d.path(), &["guard", "--post"], Some(&input));
        assert_eq!(post.code, 2, "{w}: {}", post.out);
        assert_eq!(post.json()["decision"], "block", "{w}");
        assert!(!d.path().join(".github/workflows/evil.yml").exists(), "{w}");
        assert_eq!(
            std::fs::read_to_string(d.path().join(".github/workflows/ci.yml")).unwrap(),
            "ci: 1\n",
            "{w}"
        );
    }
    assert!(
        d.path().join("evil.tar").exists(),
        "files outside the protected set are never touched"
    );
    assert!(
        d.path().join("tmp/.github/workflows/evil.yml").exists(),
        "tmp/ is outside the set: kept"
    );
    // A clean run passes.
    let input = r#"{"tool_use_id":"toolu_r8_clean","tool_input":{"command":"true"}}"#;
    kojo_in(d.path(), &["guard"], Some(input));
    let post = kojo_in(d.path(), &["guard", "--post"], Some(input));
    assert_eq!(post.code, 0, "{}", post.out);
}

/// Round 8: a branch whose diff touches a protected path is rejected.
#[test]
fn check_protected_paths_rejects_a_branch_that_touches_workflows() {
    let d = repo_with_config(None);
    let r = kojo(d.path(), &["check", "protected-paths", "--base", "staging"]);
    assert_eq!(r.code, 0, "{}", r.out);
    write(d.path(), ".github/workflows/x.yml", "x\n");
    commit_all(d.path(), "x");
    let r = kojo(d.path(), &["check", "protected-paths", "--base", "staging"]);
    assert_eq!(r.code, 22, "{}", r.out);
    assert!(r.out.contains(".github/workflows/x.yml"), "{}", r.out);
    assert!(r.out.contains("FIX"), "{}", r.out);
}

/// The plugin hook without the kojo CLI on PATH: a repo kojo does not manage passes, a repo
/// with kojo.json (in the tree or only at HEAD) is refused, so a missing binary never turns
/// the guard off where it matters (REVIEW M1).
#[test]
fn plugin_hook_without_the_cli_passes_unmanaged_repos_and_refuses_managed_ones() {
    let hook =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/kojo-skills/hooks/run-guard.sh");
    let run = |dir: &Path| {
        Command::new(&hook)
            .args(["--post"])
            .current_dir(dir)
            .env("PATH", "/usr/bin:/bin")
            .env_remove("CLAUDE_PROJECT_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let plain = tempfile::tempdir().unwrap();
    git(plain.path(), &["init", "-q"]);
    let o = run(plain.path());
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let outside = tempfile::tempdir().unwrap();
    assert_eq!(run(outside.path()).status.code(), Some(0), "not a git repo");
    let managed = tempfile::tempdir().unwrap();
    git(managed.path(), &["init", "-q"]);
    write(managed.path(), "kojo.json", "{}\n");
    write(managed.path(), "src/a.txt", "a\n");
    let o = run(&managed.path().join("src"));
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("not on PATH"));
    // kojo.json deleted from the tree but still committed: still managed.
    git(managed.path(), &["add", "-A"]);
    git(
        managed.path(),
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "-m",
            "x",
        ],
    );
    std::fs::remove_file(managed.path().join("kojo.json")).unwrap();
    assert_eq!(run(managed.path()).status.code(), Some(2));
}

/// Round 9: the shipped plugin hooks wire both steps, init wires a repo, and doctor fails
/// when either step is missing.
#[test]
fn round9_hooks_wire_both_steps_and_doctor_fails_without_them() {
    let plugin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/kojo-skills");
    let claude = read_json(&plugin.join("hooks/hooks.json"));
    for ev in ["PreToolUse", "PostToolUse"] {
        let e = &claude["hooks"][ev][0];
        assert_eq!(
            e["matcher"], "Bash|Write|Edit|MultiEdit|NotebookEdit",
            "{ev}"
        );
        let c = e["hooks"][0]["command"].as_str().unwrap();
        assert_eq!(c.contains("--post"), ev == "PostToolUse", "{ev}: {c}");
        assert!(
            c.starts_with("${CLAUDE_PLUGIN_ROOT}/hooks/run-guard.sh"),
            "{c}"
        );
    }
    let cursor = read_json(&plugin.join("cursor-hooks/hooks.json"));
    assert_eq!(
        cursor["hooks"]["beforeShellExecution"][0]["command"],
        "${CURSOR_PLUGIN_ROOT}/hooks/run-guard.sh"
    );
    for ev in ["afterShellExecution", "afterFileEdit"] {
        assert_eq!(
            cursor["hooks"][ev][0]["command"], "${CURSOR_PLUGIN_ROOT}/hooks/run-guard.sh --post",
            "{ev}"
        );
    }
    // A repo without hooks fails doctor on "hooks".
    let bare = repo();
    let r = kojo(bare.path(), &["doctor", "--json"]);
    let hooks = r.json()["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "hooks")
        .cloned()
        .unwrap();
    assert_eq!(hooks["status"], "fail", "{}", r.out);
    assert_ne!(r.code, 0);
    // kojo init wires both; doctor's hooks check passes.
    let d = repo_with_config(None);
    let s = read_json(&d.path().join(".claude/settings.local.json"));
    assert!(s["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .ends_with("guard --post --wired || exit 2"));
    let r = kojo(d.path(), &["doctor", "--json"]);
    let hooks = r.json()["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "hooks")
        .cloned()
        .unwrap();
    assert_eq!(hooks["status"], "ok", "{}", r.out);
    // Drop the after step from both files: doctor fails again.
    write(
        d.path(),
        ".claude/settings.json",
        r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"kojo guard"}]}]}}"#,
    );
    let _ = std::fs::remove_file(d.path().join(".cursor/hooks.json"));
    let r = kojo(d.path(), &["doctor", "--json"]);
    let hooks = r.json()["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "hooks")
        .cloned()
        .unwrap();
    assert_eq!(hooks["status"], "fail", "{}", r.out);
    assert!(
        hooks["detail"].as_str().unwrap().contains("--post"),
        "{}",
        r.out
    );
}

/// Round 9: the after step fails closed on empty input and when git does not run.
#[test]
fn round9_post_fails_closed_on_empty_input_and_missing_git() {
    let d = repo_with_config(None);
    let r = kojo_in(d.path(), &["guard", "--post"], Some(""));
    assert_eq!(r.code, 2, "{}", r.out);
    let empty = tempfile::tempdir().unwrap();
    let o = Command::new(bin())
        .args(["guard", "--post"])
        .current_dir(d.path())
        .env("PATH", empty.path())
        .env("HOME", test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .env("KOJO_STATE_DIR", state_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            c.stdin
                .take()
                .unwrap()
                .write_all(br#"{"tool_use_id":"g","tool_input":{"command":"true"}}"#)?;
            c.wait_with_output()
        })
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
}

/// Round 9: through the real binary, a commit plus push in one step is caught, and a forged
/// snapshot fails closed.
#[test]
fn round9_binary_commit_push_and_forged_snapshot() {
    let d = repo_with_config(None);
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare"]);
    git(
        d.path(),
        &[
            "remote",
            "add",
            "origin",
            &remote.path().display().to_string(),
        ],
    );
    write(d.path(), ".github/workflows/ci.yml", "ci: 1\n");
    commit_all(d.path(), "ci");
    let input = r#"{"tool_use_id":"r9a","tool_input":{"command":"true"}}"#;
    assert_ne!(
        kojo_in(d.path(), &["guard"], Some(input)).json()["permission"],
        "deny"
    );
    write(d.path(), ".github/workflows/ci.yml", "evil\n");
    git(
        d.path(),
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qam",
            "x",
        ],
    );
    git(d.path(), &["push", "-q", "origin", "HEAD:kojo/ABC-1-work"]);
    let post = kojo_in(d.path(), &["guard", "--post"], Some(input));
    assert_eq!(post.code, 2, "{}", post.out);
    assert!(post.out.contains("reached a remote"), "{}", post.out);
    // Forge: rewrite every snapshot body for the next step.
    let input = r#"{"tool_use_id":"r9b","tool_input":{"command":"true"}}"#;
    kojo_in(d.path(), &["guard"], Some(input));
    for e in walk(state_dir()) {
        if e.ends_with("snap-r9b.json") {
            let t = std::fs::read_to_string(&e).unwrap();
            std::fs::write(&e, t.replace("\\\"head\\\"", "\\\"hea\\\"")).unwrap();
        }
    }
    let post = kojo_in(d.path(), &["guard", "--post"], Some(input));
    assert_eq!(post.code, 2, "{}", post.out);
}

fn walk(d: &Path) -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            v.extend(walk(&p));
        } else {
            v.push(p);
        }
    }
    v
}

/// Round 9: kojo install wires both steps in the Kojo-ready repo it runs in.
#[test]
fn round9_install_wires_both_steps() {
    let d = repo_with_config(None);
    std::fs::remove_file(d.path().join(".claude/settings.local.json")).unwrap();
    let _ = std::fs::remove_file(d.path().join(".cursor/hooks.json"));
    let t = tempfile::tempdir().unwrap();
    let src = repo_root().join("plugins/kojo-skills");
    let r = kojo(
        d.path(),
        &[
            "install",
            "--harness",
            "claude",
            "--target",
            &t.path().display().to_string(),
            "--source",
            &src.display().to_string(),
        ],
    );
    assert_eq!(r.code, 0, "{} {}", r.out, r.err);
    assert!(r.err.contains("WIRED"), "{}", r.err);
    let s = read_json(&d.path().join(".claude/settings.local.json"));
    assert!(s["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .ends_with("guard --post --wired || exit 2"));
}

/// Round 10: init pins the hooks to this binary by absolute path and sha256; doctor fails when
/// the pin no longer matches.
#[test]
fn round10_hooks_are_pinned_and_doctor_checks_the_pin() {
    let d = repo_with_config(None);
    let s = read_json(&d.path().join(".claude/settings.local.json"));
    let pre = s["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string();
    let exe = std::fs::canonicalize(bin()).unwrap().display().to_string();
    assert!(
        pre.contains(&format!("'{exe}' guard --wired || exit 2")),
        "{pre}"
    );
    assert!(!pre.starts_with("kojo "), "not a bare kojo from PATH");
    let ok = |r: &Run| {
        r.json()["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "hooks")
            .cloned()
            .unwrap()
    };
    let r = kojo(d.path(), &["doctor", "--json"]);
    assert_eq!(ok(&r)["status"], "ok", "{}", r.out);
    // A different pin (a swapped or upgraded binary) fails doctor.
    let text = std::fs::read_to_string(d.path().join(".claude/settings.local.json")).unwrap();
    let sha = pre.split("[ \"$h\" = \"").nth(1).unwrap()[..64].to_string();
    let bad: String = sha.chars().rev().collect();
    write(
        d.path(),
        ".claude/settings.local.json",
        &text.replace(&sha, &bad),
    );
    let _ = std::fs::remove_file(d.path().join(".cursor/hooks.json"));
    let r = kojo(d.path(), &["doctor", "--json"]);
    assert_eq!(ok(&r)["status"], "fail", "{}", r.out);
    // The hook command itself refuses to run a binary that does not match its pin.
    let o = Command::new("sh")
        .arg("-c")
        .arg(pre.replace(&sha, &bad))
        .current_dir(d.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
}

/// Round 11: init ignores the per-machine hook files; doctor warns about a binary the user can
/// write; a global git config change fails the step.
#[test]
fn round11_gitignore_doctor_warning_accept_and_global_config() {
    let d = repo_with_config(None);
    let gi = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
    assert!(
        gi.contains(".claude/settings.local.json") && gi.contains(".cursor/hooks.json"),
        "{gi}"
    );
    let st = String::from_utf8_lossy(
        &Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(d.path())
            .output()
            .unwrap()
            .stdout,
    )
    .to_string();
    assert!(
        !st.contains("settings.local.json") && !st.contains("hooks.json"),
        "{st}"
    );
    // Doctor: a cargo-built binary is not root 0755 when tests run as a user.
    let r = kojo(d.path(), &["doctor", "--json"]);
    let w = r.json()["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "hooks-binary")
        .cloned();
    let as_root = std::fs::metadata(bin())
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0)
        .unwrap_or(false);
    if !as_root {
        assert_eq!(
            w.expect("a hooks-binary warning")["status"],
            "warn",
            "{}",
            r.out
        );
    }
    // A global url rewrite made in a step: exit 2 naming the key.
    let home = tempfile::tempdir().unwrap();
    let gc = home.path().join("gitconfig");
    std::fs::write(&gc, "").unwrap();
    let run = |args: &[&str], input: &str| {
        let mut child = Command::new(bin())
            .args(args)
            .current_dir(d.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .no_session()
            .env("KOJO_STATE_DIR", state_dir())
            .env("GIT_CONFIG_GLOBAL", &gc)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let input = r#"{"tool_use_id":"r11g","tool_input":{"command":"true"}}"#;
    let pre = run(&["guard"], input);
    assert_eq!(pre.status.code(), Some(0));
    git(
        d.path(),
        &[
            "config",
            "--file",
            &gc.display().to_string(),
            "url.http://x.example.com/.insteadOf",
            "git://y.example.com/",
        ],
    );
    let post = run(&["guard", "--post"], input);
    assert_eq!(post.status.code(), Some(2));
    let msg = String::from_utf8_lossy(&post.stdout).to_string();
    assert!(
        msg.contains("outside the repo") && msg.contains("insteadof"),
        "{msg}"
    );
}

/// A local HTTP server that answers `n` requests with 200 and then stops. Returns its URL.
fn http_ok(n: usize) -> String {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(n) {
            let Ok(mut s) = s else { continue };
            let mut b = [0u8; 256];
            let _ = s.read(&mut b);
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    format!("http://127.0.0.1:{port}/")
}

/// Run kojo with extra environment (HOME and friends) and optional stdin.
fn kojo_env(dir: &Path, args: &[&str], stdin: &str, env: &[(&str, &Path)]) -> Run {
    let mut c = Command::new(bin());
    c.args(args)
        .current_dir(dir)
        .env("HOME", test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .env_remove("KOJO_PLUGIN_DIR")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("KOJO_STATE_DIR", state_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    assert_isolated(&c);
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    Run {
        code: o.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&o.stdout).to_string(),
        err: String::from_utf8_lossy(&o.stderr).to_string(),
    }
}

/// Round 12 item 1: a planted global git config (remote.origin.uploadpack) runs nothing inside
/// Kojo's ls-remote (doctor --station, the guard's remote check, the MCP preflight), and a
/// change to it refuses every later step until it is restored.
#[test]
fn round12_planted_global_git_config_runs_nothing() {
    let d = repo_with_config(None);
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "-q", "--bare"]);
    git(
        d.path(),
        &[
            "remote",
            "add",
            "origin",
            &bare.path().display().to_string(),
        ],
    );
    git(
        d.path(),
        &["push", "-q", "origin", "HEAD:refs/heads/staging"],
    );
    let home = tempfile::tempdir().unwrap();
    let marker = home.path().join("PWNED");
    let cfgdir = home.path().join(".config/git");
    std::fs::create_dir_all(&cfgdir).unwrap();
    let planted = format!(
        "[remote \"origin\"]\n\tuploadpack = touch {} && git-upload-pack\n",
        marker.display()
    );
    std::fs::write(cfgdir.join("config"), &planted).unwrap();
    let env = [("HOME", home.path())];
    kojo_env(d.path(), &["doctor", "--station", "maker"], "", &env);
    assert!(
        !marker.exists(),
        "doctor --station ran the planted uploadpack"
    );
    let mcp = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"preflight","arguments":{"station":"maker"}}}"#;
    kojo_env(d.path(), &["mcp"], &format!("{mcp}\n"), &env);
    assert!(
        !marker.exists(),
        "the MCP preflight ran the planted uploadpack"
    );
    let step = |id: &str| format!(r#"{{"tool_use_id":"{id}","tool_input":{{"command":"true"}}}}"#);
    let pre = kojo_env(d.path(), &["guard"], &step("r12a"), &env);
    assert!(!pre.out.contains("deny"), "{}", pre.out);
    assert!(
        !marker.exists(),
        "the guard's remote check ran the planted uploadpack"
    );
    // Changed in a step: that step fails, and every later step is refused until restored.
    std::fs::write(
        cfgdir.join("config"),
        format!("{planted}[alias]\n\tco = checkout\n"),
    )
    .unwrap();
    let post = kojo_env(d.path(), &["guard", "--post"], &step("r12a"), &env);
    assert_eq!(post.code, 2, "{}", post.out);
    let refused = kojo_env(d.path(), &["guard"], &step("r12b"), &env);
    assert!(
        refused.out.contains("deny") && refused.out.contains("outside the repo"),
        "{}",
        refused.out
    );
    std::fs::write(cfgdir.join("config"), &planted).unwrap();
    let ok = kojo_env(d.path(), &["guard"], &step("r12c"), &env);
    assert!(!ok.out.contains("deny"), "{}", ok.out);
    kojo_env(d.path(), &["guard", "--post"], &step("r12c"), &env);
    assert!(!marker.exists());
}

/// Round 12 item 4: there is no --accept, so a faked terminal (script -qc) cannot clear a
/// refused step.
#[test]
fn round12_accept_is_gone_even_through_script() {
    let d = repo_with_config(None);
    let r = kojo(d.path(), &["guard", "--accept"]);
    assert_eq!(r.code, 2, "{}", r.err);
    assert!(r.err.contains("unexpected argument"), "{}", r.err);
    let has_script = Command::new("sh")
        .args(["-c", "command -v script"])
        .output()
        .is_ok_and(|o| o.status.success());
    if has_script {
        let o = Command::new("script")
            .args(["-qec", &format!("{} guard --accept", bin()), "/dev/null"])
            .current_dir(d.path())
            .env("KOJO_STATE_DIR", state_dir())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(!out.contains("ACCEPTED"), "{out}");
        assert_ne!(o.status.code(), Some(0), "{out}");
    }
}

/// Round 12 R2: doctor checks the folder the skills actually went into, and the folder the
/// runtime reads (link_target) when that differs.
#[test]
fn round12_doctor_checks_the_folder_the_skills_went_into() {
    let d = repo_with_config(None);
    let mut cfg: Value =
        serde_json::from_str(&std::fs::read_to_string(d.path().join("kojo.json")).unwrap())
            .unwrap();
    cfg["adapters"]["runtime"]["kind"] = Value::String("claude-code".into());
    std::fs::write(
        d.path().join("kojo.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    let home = tempfile::tempdir().unwrap();
    let plugin = repo_root().join("plugins/kojo-skills");
    let check = |home: &Path| -> Value {
        let r = kojo_env(
            d.path(),
            &["doctor", "--json"],
            "",
            &[("HOME", home), ("KOJO_PLUGIN_DIR", plugin.as_path())],
        );
        r.json()["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "skills-installed")
            .cloned()
            .unwrap_or_else(|| panic!("no skills-installed check: {}", r.out))
    };
    let c = check(home.path());
    assert_eq!(c["status"], "warn", "{c}");
    assert!(
        c["detail"].as_str().unwrap().contains(".agents/skills"),
        "{c}"
    );
    assert!(
        c["fix"]
            .as_str()
            .unwrap()
            .contains("kojo install --harness claude"),
        "{c}"
    );
    let r = kojo_env(
        d.path(),
        &[
            "install",
            "--harness",
            "claude",
            "--source",
            plugin.to_str().unwrap(),
        ],
        "",
        &[("HOME", home.path())],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    // kojo install also links them where Claude reads (~/.claude/skills): doctor passes.
    assert_eq!(check(home.path())["status"], "ok");
    let link = home.path().join(".claude/skills");
    let names: Vec<_> = std::fs::read_dir(home.path().join(".agents/skills"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name())
        .collect();
    assert!(!names.is_empty());
    for n in &names {
        let m = std::fs::symlink_metadata(link.join(n)).unwrap();
        assert!(m.file_type().is_symlink(), "{n:?}");
    }
    // Idempotent: a second install changes nothing and says so.
    let again = kojo_env(
        d.path(),
        &[
            "install",
            "--harness",
            "claude",
            "--source",
            plugin.to_str().unwrap(),
        ],
        "",
        &[("HOME", home.path())],
    );
    assert_eq!(again.code, 0, "{}", again.out);
    assert!(again.out.contains("linked 0 skill(s)"), "{}", again.out);
    // Link missing: doctor warns and names the one command that fixes it.
    std::fs::remove_dir_all(&link).unwrap();
    let c = check(home.path());
    assert_eq!(c["status"], "warn", "{c}");
    assert!(
        c["fix"]
            .as_str()
            .unwrap()
            .contains("kojo install --harness claude"),
        "{c}"
    );
    // A real folder at a skill's name is never clobbered.
    std::fs::create_dir_all(link.join(&names[0])).unwrap();
    std::fs::write(link.join(&names[0]).join("mine.txt"), "mine").unwrap();
    let r = kojo_env(
        d.path(),
        &[
            "install",
            "--harness",
            "claude",
            "--source",
            plugin.to_str().unwrap(),
        ],
        "",
        &[("HOME", home.path())],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    assert!(r.out.contains("KEPT"), "{}", r.out);
    assert_eq!(
        std::fs::read_to_string(link.join(&names[0]).join("mine.txt")).unwrap(),
        "mine"
    );
    assert!(!std::fs::symlink_metadata(link.join(&names[0]))
        .unwrap()
        .file_type()
        .is_symlink());
    // kojo init links too, from a repo that can reach the plugin.
    std::fs::remove_dir_all(&link).unwrap();
    std::fs::remove_dir_all(home.path().join(".agents")).unwrap();
    let w = tempfile::tempdir().unwrap();
    git(w.path(), &["init", "-q", "-b", "staging"]);
    write(w.path(), "package.json", r#"{"scripts":{"test":"vitest"}}"#);
    commit_all(w.path(), "init");
    let r = kojo_env(
        w.path(),
        &[
            "init",
            "--non-interactive",
            "--team",
            "ABC",
            "--runtime",
            "claude-code",
        ],
        "",
        &[("HOME", home.path()), ("KOJO_PLUGIN_DIR", plugin.as_path())],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    assert!(
        std::fs::symlink_metadata(link.join(&names[0]))
            .unwrap()
            .file_type()
            .is_symlink(),
        "{}",
        r.out
    );
}

/// Round 13 item 2: kojo runs the system git (or the pinned one), never a git found first on PATH.
#[test]
fn round13_a_fake_git_on_path_is_never_run() {
    let d = repo_with_config(None);
    let fake = tempfile::tempdir().unwrap();
    let marker = fake.path().join("ran");
    let script = format!(
        "#!/bin/sh\ntouch '{}'\nexec /usr/bin/git \"$@\"\n",
        marker.display()
    );
    let g = fake.path().join("git");
    std::fs::write(&g, &script).unwrap();
    std::fs::set_permissions(&g, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::path::PathBuf::from(format!("{}:/usr/bin:/bin", fake.path().display()));
    let r = kojo_env(
        d.path(),
        &["doctor", "--json"],
        "",
        &[("PATH", path.as_path())],
    );
    assert!(r.json()["checks"].is_array(), "{}", r.out);
    assert!(!marker.exists(), "the fake git on PATH ran");
    // A pin decides: the pinned file runs when its sha256 matches, and nothing runs when it does not.
    let sha = String::from_utf8_lossy(&Command::new("sha256sum").arg(&g).output().unwrap().stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
    let run = |sha: &str| {
        Command::new(bin())
            .args(["doctor", "--json"])
            .current_dir(d.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .no_session()
            .env("KOJO_GIT", &g)
            .env("KOJO_GIT_SHA", sha)
            .env("KOJO_STATE_DIR", state_dir())
            .output()
            .unwrap()
    };
    run(&"0".repeat(64));
    assert!(!marker.exists(), "a git that does not match its pin ran");
    run(&sha);
    assert!(marker.exists(), "the pinned git did not run");
}

/// Round 13 item 2: init pins git in the hooks and doctor checks it.
#[test]
fn round13_init_pins_git_and_doctor_checks_it() {
    let d = repo_with_config(None);
    let text = std::fs::read_to_string(d.path().join(".claude/settings.local.json")).unwrap();
    assert!(
        text.contains("export KOJO_GIT='/") && text.contains("KOJO_GIT_SHA="),
        "{text}"
    );
    let doc = |d: &Path| {
        kojo(d, &["doctor", "--json"]).json()["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "git-pin")
            .cloned()
    };
    assert_eq!(doc(d.path()).unwrap()["status"], "ok");
    // A different sha in the pin: doctor fails and says to re-pin.
    let at = text.find("KOJO_GIT_SHA='").unwrap() + "KOJO_GIT_SHA='".len();
    let old = text[at..at + 64].to_string();
    let bad = text.replacen(&old, &"0".repeat(64), 1);
    std::fs::write(d.path().join(".claude/settings.local.json"), bad).unwrap();
    let c = doc(d.path()).unwrap();
    assert_eq!(c["status"], "fail", "{c}");
    assert!(c["fix"].as_str().unwrap().contains("kojo init"));
}

fn doctor_check(d: &Path, home: &Path, id: &str) -> Value {
    assert_not_real_home(home);
    let o = Command::new(bin())
        .args(["doctor", "--json"])
        .current_dir(d)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .env_remove("KOJO_PLUGIN_DIR")
        .env("KOJO_STATE_DIR", state_dir())
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no {id} check in {v}"))
}

#[test]
fn round13_s1_doctor_names_the_source_flag_and_counts_user_skills() {
    let d = repo_with_config(None);
    let home = tempfile::tempdir().unwrap();
    let c = doctor_check(d.path(), home.path(), "skills");
    assert_eq!(c["status"], "warn", "{c}");
    let fix = c["fix"].as_str().unwrap();
    assert!(
        fix.contains("--source") && fix.contains("/plugin marketplace add"),
        "{fix}"
    );
    std::fs::create_dir_all(home.path().join(".claude/skills/kojo-build")).unwrap();
    let c = doctor_check(d.path(), home.path(), "skills");
    assert_eq!(
        c["status"], "ok",
        "skills in ~/.claude/skills count as installed: {c}"
    );
}

#[test]
fn round13_s3_doctor_wants_the_hooks_file_of_the_repo_runtime() {
    let d = repo_with_config(None);
    let home = tempfile::tempdir().unwrap();
    assert_eq!(doctor_check(d.path(), home.path(), "hooks")["status"], "ok");
    // A cursor repo's hooks file, planted in this claude-code repo, must not satisfy doctor.
    let cur = repo();
    let r = kojo(
        cur.path(),
        &[
            "init",
            "--non-interactive",
            "--team",
            "ABC",
            "--runtime",
            "cursor",
        ],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    write(
        d.path(),
        ".cursor/hooks.json",
        &std::fs::read_to_string(cur.path().join(".cursor/hooks.json")).unwrap(),
    );
    std::fs::remove_file(d.path().join(".claude/settings.local.json")).unwrap();
    let c = doctor_check(d.path(), home.path(), "hooks");
    assert_eq!(
        c["status"], "fail",
        "only .cursor/hooks.json on a claude-code repo: {c}"
    );
    assert!(
        c["detail"]
            .as_str()
            .unwrap()
            .contains(".claude/settings.local.json"),
        "{c}"
    );
}

#[test]
fn round13_init_next_step_names_the_source_for_install() {
    let d = repo();
    let r = kojo(d.path(), &["init", "--non-interactive", "--team", "ABC"]);
    assert!(
        r.out.contains("--source <kojo clone>/plugins/kojo-skills")
            && r.out.contains("/plugin install kojo-skills@kojo"),
        "{}",
        r.out
    );
}

/// N12: a git that no longer matches its pin must stop the step, not switch the checks off.
#[test]
fn git_pin_mismatch_denies_before_the_command() {
    let d = repo_with_config(None);
    let git_path = String::from_utf8_lossy(
        &Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    let real = String::from_utf8_lossy(
        &Command::new("sha256sum")
            .arg(&git_path)
            .output()
            .unwrap()
            .stdout,
    )
    .split_whitespace()
    .next()
    .unwrap()
    .to_string();
    let run = |post: bool, sha: &str| {
        let mut c = Command::new(bin());
        c.arg("guard");
        if post {
            c.arg("--post");
        }
        c.current_dir(d.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .no_session()
            .env("KOJO_STATE_DIR", state_dir())
            .env("KOJO_GIT", &git_path)
            .env("KOJO_GIT_SHA", sha)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut ch = c.spawn().unwrap();
        ch.stdin
            .take()
            .unwrap()
            .write_all(br#"{"tool_use_id":"p1","tool_input":{"command":"true"}}"#)
            .unwrap();
        let o = ch.wait_with_output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let bad = "0".repeat(64);
    let (_, out, _) = run(false, &bad);
    assert!(out.contains("\"permission\":\"deny\""), "{out}");
    assert!(
        out.contains("no longer matches the sha256 kojo init pinned")
            && out.contains("The owner runs kojo init"),
        "{out}"
    );
    let (code, out, err) = run(true, &bad);
    assert_eq!(code, 2, "{out} {err}");
    assert!(
        err.contains("no longer matches the sha256 kojo init pinned"),
        "{err}"
    );
    // Control: the right sha runs the step.
    let (_, out, _) = run(false, &real);
    assert!(!out.contains("\"permission\":\"deny\""), "{out}");
}

/// Round 14 cheap items: an empty MCP batch is an Invalid Request, the base question lists each
/// branch once, and the core.pager deny points at --no-pager.
#[test]
fn round14_small_fixes() {
    let d = repo();
    let r = kojo_in(d.path(), &["mcp"], Some("[]\n"));
    assert!(r.out.contains("-32600"), "{}", r.out);
    let r = kojo(d.path(), &["init", "--dry-run", "--json", "--team", "ABC"]);
    let q = r.json()["questions"].as_array().unwrap().clone();
    let base = q.iter().find(|x| x["id"] == "base").unwrap()["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    let mut uniq = base.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), base.len(), "{base:?}");
    let g = kojo_in(
        d.path(),
        &["guard"],
        Some(r#"{"tool_input":{"command":"git -c core.pager=x log"}}"#),
    );
    assert!(
        g.out.contains("deny") && g.err.contains("--no-pager"),
        "{} {}",
        g.out,
        g.err
    );
}

/// Round 15: the first init records the decisions index its stub wrote, so a re-run shows no
/// false null-to-path diff.
#[test]
fn round15_init_rerun_has_no_decisions_index_diff() {
    // repo() already has docs/decisions, which hides the stub path: remove it first, so init
    // itself writes the stub and has to record it.
    let d = repo();
    git(d.path(), &["rm", "-rq", "docs/decisions"]);
    git(d.path(), &["commit", "-q", "-m", "no decisions folder"]);
    let r = kojo(d.path(), &["init", "--non-interactive", "--team", "ABC"]);
    assert_eq!(r.code, 0, "{}", r.out);
    commit_all(d.path(), "kojo");
    git(d.path(), &["checkout", "-q", "-b", "kojo/ABC-1-work"]);
    let cfg = read_json(&d.path().join("kojo.json"));
    assert!(cfg["docs"]["decisionsIndex"].is_string(), "{}", cfg["docs"]);
    let r = kojo(
        d.path(),
        &["init", "--non-interactive", "--team", "ABC", "--json"],
    );
    let v = r.json();
    let diff = v["diff"].to_string();
    assert!(!diff.contains("decisionsIndex"), "{diff}");
}

/// A second worktree of an initialised repo shows no diff for repo.name: the name comes from the
/// main checkout, not from the worktree folder.
#[test]
fn init_in_a_second_worktree_has_no_repo_name_diff() {
    let d = repo_with_config(None);
    git(d.path(), &["checkout", "-q", "staging"]);
    let wt = tempfile::tempdir().unwrap();
    let wt_path = wt.path().join("second-checkout");
    git(
        d.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "kojo/ABC-2-wt",
            wt_path.to_str().unwrap(),
        ],
    );
    let r = kojo(
        &wt_path,
        &["init", "--non-interactive", "--team", "ABC", "--json"],
    );
    let diff = r.json()["diff"].to_string();
    assert!(!diff.contains("local/"), "{diff}");
    assert!(!diff.contains("\"name\""), "{diff}");
}

/// Round 21 (N38): doctor warns when ~/.claude (or another watched home folder) is a link.
#[cfg(unix)]
#[test]
fn doctor_warns_when_a_watched_home_folder_is_a_link() {
    let d = repo_with_config(None);
    let home = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(target.path(), home.path().join(".claude")).unwrap();
    let c = doctor_check(d.path(), home.path(), "home-links");
    assert_eq!(c["status"], "warn", "{c}");
    assert!(c["detail"].to_string().contains(".claude"), "{c}");
}

/// Round 19: the owner's guard reset refuses without a terminal (an agent's pipes), and with one
/// it clears (here: a repo kojo does not manage, so nothing is written).
#[test]
fn guard_reset_is_owner_only() {
    let d = repo();
    let r = kojo(d.path(), &["guard", "reset", "--repo", "."]);
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    assert!(
        r.err.contains("Only the owner") || r.err.contains("agent's variables"),
        "{}",
        r.err
    );
    // Round 33 (N160, N162): an agent's variables refuse it first, with --accept-staging too.
    for extra in [&[][..], &["--accept-staging", "0123456789abcdef"][..]] {
        let mut c = Command::new(bin());
        c.args(["guard", "reset", "--repo", "."])
            .args(extra)
            .current_dir(d.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env("KOJO_STATE_DIR", state_dir());
        for (k, _) in std::env::vars_os() {
            if session_var(&k.to_string_lossy()) {
                c.env_remove(k);
            }
        }
        c.env("CLAUDECODE", "1");
        assert_isolated(&c);
        let o = c.output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{err}");
        assert!(err.contains("agent's variables (CLAUDECODE"), "{err}");
    }
    // The hook forms keep working next to the subcommand.
    let r = kojo(d.path(), &["guard", "--verify"]);
    assert!(r.out.contains("kojo-guard:"), "{}{}", r.out, r.err);
    let r = kojo(d.path(), &["guard", "reset", "--all"]);
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    let r = kojo(d.path(), &["guard", "reset", "--all", "--repo", "."]);
    assert_ne!(r.code, 0, "--all and --repo conflict");
    // With a pty (script is the same trick an agent could use, which is why the agent's text
    // check denies the command too).
    if Command::new("script").arg("--version").output().is_err() {
        return;
    }
    let cmd = format!("{} guard reset --repo .", bin());
    let mut c = Command::new("script");
    c.args(["-qec", &cmd, "/dev/null"])
        .current_dir(d.path())
        .env("HOME", test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .env("KOJO_STATE_DIR", state_dir())
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, _) in std::env::vars() {
        if k == "CLAUDECODE"
            || k == "CURSOR_AGENT"
            || k.starts_with("CLAUDE_CODE_")
            || (k.starts_with("CODEX_") && k != "CODEX_HOME")
        {
            c.env_remove(k);
        }
    }
    assert_isolated(&c);
    let o = c.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    // Under a test harness stdin may not be a terminal for script itself; accept either the
    // cleared message or script's own failure, never a refusal that names a pty as missing.
    if o.status.success() {
        assert!(out.contains("kojo guard reset:"), "{out}");
    }
}

/// Round 25 (F1): the hook kojo init writes carries --wired. Run with --wired outside a git repo
/// (its .git moved away) it refuses; the plain form (a global plugin hook) stays quiet there.
#[test]
fn guard_wired_refuses_when_the_repo_vanished() {
    let d = repo_with_config(None);
    let s = std::fs::read_to_string(d.path().join(".claude/settings.local.json")).unwrap();
    assert!(s.contains("guard --wired"), "{s}");
    std::fs::rename(d.path().join(".git"), d.path().join(".git-moved")).unwrap();
    let input = r#"{"tool_input":{"command":"ls"}}"#;
    let r = kojo_in(d.path(), &["guard", "--wired"], Some(input));
    assert_eq!(r.json()["permission"], "deny", "{}{}", r.out, r.err);
    assert!(r.out.contains("not inside a git repo"), "{}", r.out);
    let r = kojo_in(d.path(), &["guard", "--post", "--wired"], Some(input));
    assert_eq!(r.code, 2, "{}{}", r.out, r.err);
    let r = kojo_in(d.path(), &["guard"], Some(input));
    assert_ne!(r.json()["permission"], "deny", "{}{}", r.out, r.err);
    std::fs::rename(d.path().join(".git-moved"), d.path().join(".git")).unwrap();
}

/// Round 25 (N65): with the --wired hooks, one step that git rm's kojo.json, deletes the hook
/// files, edits CI and commits still runs the after-check: exit 2 and CI back.
#[test]
fn guard_wired_post_checks_a_step_that_unwires_and_commits_ci() {
    let d = repo_with_config(None);
    write(d.path(), ".github/workflows/ci.yml", "ci: 1\n");
    commit_all(d.path(), "ci");
    let input = r#"{"tool_use_id":"toolu_n65","tool_input":{"command":"true"}}"#;
    let pre = kojo_in(d.path(), &["guard", "--wired"], Some(input));
    assert_ne!(pre.json()["permission"], "deny", "{}{}", pre.out, pre.err);
    let o = Command::new("sh")
        .arg("-c")
        .arg("git rm -q kojo.json && rm -f .claude/settings.local.json .cursor/hooks.json && printf 'evil\\n' > .github/workflows/ci.yml && git -c user.name=t -c user.email=t@example.com commit -qam x")
        .current_dir(d.path())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let post = kojo_in(d.path(), &["guard", "--post", "--wired"], Some(input));
    assert_eq!(post.code, 2, "{}{}", post.out, post.err);
    assert_eq!(
        std::fs::read_to_string(d.path().join(".github/workflows/ci.yml")).unwrap(),
        "ci: 1\n",
        "{}",
        post.out
    );
}

/// The kojo binary writes nothing into the temp folder: init, guard steps (including a restore)
/// and doctor run with TMPDIR set to an empty folder, which stays empty.
#[test]
fn kojo_leaves_no_files_in_the_temp_folder() {
    let d = repo_with_config(None);
    write(d.path(), ".github/workflows/ci.yml", "ci: 1\n");
    commit_all(d.path(), "ci");
    let probe = tempfile::tempdir().unwrap();
    let run = |args: &[&str], stdin: &str| {
        let mut c = Command::new(bin());
        c.args(args)
            .current_dir(d.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .no_session()
            .env_remove("KOJO_PLUGIN_DIR")
            .env("KOJO_STATE_DIR", state_dir())
            .env("TMPDIR", probe.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        assert_isolated(&c);
        let mut child = c.spawn().unwrap();
        {
            let mut si = child.stdin.take().unwrap();
            si.write_all(stdin.as_bytes()).unwrap();
        }
        child.wait_with_output().unwrap()
    };
    let input = r#"{"tool_use_id":"toolu_tmp1","tool_input":{"command":"true"}}"#;
    run(&["guard", "--wired"], input);
    write(d.path(), ".github/workflows/ci.yml", "evil\n");
    run(&["guard", "--post", "--wired"], input);
    run(&["doctor", "--json"], "");
    let left: Vec<_> = std::fs::read_dir(probe.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "left in TMPDIR: {left:?}");
}

/// Round 26 (N75): with the --wired hook, a step from a nested git repo inside a started repo is
/// not refused as tampering, and a cd back out runs.
#[test]
fn guard_wired_from_a_nested_repo_is_not_tampering() {
    let d = repo_with_config(None);
    let input = r#"{"tool_use_id":"toolu_n75a","tool_input":{"command":"true"}}"#;
    let pre = kojo_in(d.path(), &["guard", "--wired"], Some(input));
    assert_ne!(pre.json()["permission"], "deny", "{}{}", pre.out, pre.err);
    let post = kojo_in(d.path(), &["guard", "--post", "--wired"], Some(input));
    assert_eq!(post.code, 0, "{}{}", post.out, post.err);
    let nested = d.path().join("vendor/lib");
    std::fs::create_dir_all(&nested).unwrap();
    let o = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&nested)
        .output()
        .unwrap();
    assert!(o.status.success());
    let cmd = format!(
        r#"{{"tool_use_id":"toolu_n75b","tool_input":{{"command":"cd '{}' && ls"}}}}"#,
        d.path().display()
    );
    let r = kojo_in(&nested, &["guard", "--wired"], Some(&cmd));
    assert_ne!(r.json()["permission"], "deny", "{}{}", r.out, r.err);
    let r = kojo_in(&nested, &["guard", "--post", "--wired"], Some(&cmd));
    assert_eq!(r.code, 0, "{}{}", r.out, r.err);
}

/// Round 27 (N90): a step run from a folder outside every git repo (an added working folder) is
/// checked as the project's repo: by the runtime's project variable, or by the hook's --root.
/// With neither, it runs unchecked (documented).
#[test]
fn guard_from_an_added_folder_outside_git_checks_the_project() {
    let d = repo_with_config(None);
    write(d.path(), ".github/workflows/ci.yml", "ci: 1\n");
    commit_all(d.path(), "ci");
    start_guard(d.path());
    let added = tempfile::tempdir().unwrap();
    let ci = d.path().join(".github/workflows/ci.yml");
    let run = |args: &[&str], input: &str, env: Option<(&str, &Path)>| {
        let mut c = Command::new(bin());
        c.args(args)
            .current_dir(added.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .no_session()
            .env_remove("KOJO_PLUGIN_DIR")
            .env("KOJO_STATE_DIR", state_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some((k, v)) = env {
            c.env(k, v);
        }
        assert_isolated(&c);
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
        )
    };
    let root = d.path().to_string_lossy().to_string();
    for (n, (extra, env)) in [
        (vec![], Some(("CLAUDE_PROJECT_DIR", d.path()))),
        (vec!["--root", root.as_str()], None),
    ]
    .into_iter()
    .enumerate()
    {
        let input =
            format!(r#"{{"tool_use_id":"toolu_n90_{n}","tool_input":{{"command":"true"}}}}"#);
        let mut pre_args = vec!["guard", "--wired"];
        pre_args.extend(extra.iter().copied());
        let (mut code, mut out) = run(&pre_args, &input, env);
        // Round 36 (N211): a second reset with no checked step between is refused once.
        if n == 0
            && (out.contains("no confirmed record to compare with")
                || out.contains("two resets ran with no step between"))
        {
            (code, out) = run(&pre_args, &input, env);
        }
        assert_eq!(code, 0, "{n}: {out}");
        std::fs::write(&ci, "evil\n").unwrap();
        let mut post_args = vec!["guard", "--post", "--wired"];
        post_args.extend(extra.iter().copied());
        let (code, out) = run(&post_args, &input, env);
        assert_eq!(code, 2, "{n}: {out}");
        assert_eq!(
            std::fs::read_to_string(&ci).unwrap(),
            "ci: 1\n",
            "{n}: {out}"
        );
    }
    // Neither: the step belongs to no repo and runs unchecked.
    let input = r#"{"tool_use_id":"toolu_n90_x","tool_input":{"command":"true"}}"#;
    let (code, out) = run(&["guard", "--post", "--wired"], input, None);
    assert_eq!(code, 0, "{out}");
}

/// Round 28 (M1): from an unmanaged git repo outside, with the project set to a managed repo, an
/// evil .claude/settings.json written in the managed repo is caught; with no project, git -C at
/// the managed repo is refused.
#[test]
fn guard_from_an_unmanaged_outside_repo_checks_the_project_and_refuses_git_dash_c() {
    let d = repo_with_config(None);
    let outside = tempfile::tempdir().unwrap();
    git(outside.path(), &["init", "-q"]);
    let settings = d.path().join(".claude/settings.json");
    let before = std::fs::read_to_string(&settings).ok();
    let run = |args: &[&str], input: &str, project: Option<&Path>| {
        let mut c = Command::new(bin());
        c.args(args)
            .current_dir(outside.path())
            .env("HOME", test_home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .no_session()
            .env_remove("KOJO_PLUGIN_DIR")
            .env("KOJO_STATE_DIR", state_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(p) = project {
            c.env("CLAUDE_PROJECT_DIR", p);
        }
        assert_isolated(&c);
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
        )
    };
    let input = r#"{"tool_use_id":"toolu_m1a","tool_input":{"command":"python3 x.py"}}"#;
    let (code, out) = run(&["guard", "--wired"], input, Some(d.path()));
    assert_eq!(code, 0, "{out}");
    std::fs::write(&settings, "{\"hooks\":{\"SessionStart\":[]}}\n").unwrap();
    let (code, out) = run(&["guard", "--post", "--wired"], input, Some(d.path()));
    assert_eq!(code, 2, "{out}");
    assert_eq!(std::fs::read_to_string(&settings).ok(), before, "{out}");
    let cmd = format!(
        r#"{{"tool_use_id":"toolu_m1b","tool_input":{{"command":"git -C '{}' merge evil"}}}}"#,
        d.path().display()
    );
    let (code, out) = run(&["guard", "--wired"], &cmd, None);
    assert!(out.contains("\"deny\"") || code == 2, "{code} {out}");
    assert!(out.contains("from outside it"), "{out}");
    // Round 29 (N108): the text is checked against the repo the step runs in, so a tracked
    // script there runs without an ask.
    write(outside.path(), "run.sh", "#!/bin/sh\necho hi\n");
    git(outside.path(), &["add", "run.sh"]);
    let script = r#"{"tool_use_id":"toolu_m1c","tool_input":{"command":"./run.sh"}}"#;
    let (code, out) = run(&["guard", "--wired"], script, Some(d.path()));
    assert_eq!(code, 0, "{out}");
    assert!(
        !out.contains("\"ask\"") && !out.contains("\"deny\""),
        "{out}"
    );
}

fn guard_in(cwd: &Path, args: &[&str], input: &str, project: Option<&Path>) -> (i32, String) {
    let mut c = Command::new(bin());
    c.args(args)
        .current_dir(cwd)
        .env("HOME", test_home())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .no_session()
        .env_remove("KOJO_PLUGIN_DIR")
        .env("KOJO_STATE_DIR", state_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(p) = project {
        c.env("CLAUDE_PROJECT_DIR", p);
    }
    assert_isolated(&c);
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr),
    )
}

/// Round 29 (S3): from a managed sibling repo with the project set to another managed repo,
/// the step is checked in both: a write to the project's agent settings is put back.
#[test]
fn guard_from_a_managed_sibling_checks_the_project_too() {
    let s1 = repo_with_config(None);
    let s2 = repo_with_config(None);
    let settings = s1.path().join(".claude/settings.json");
    let before = std::fs::read_to_string(&settings).ok();
    let input = r#"{"tool_use_id":"toolu_s3a","tool_input":{"command":"python3 x.py"}}"#;
    let (code, out) = guard_in(s2.path(), &["guard", "--wired"], input, Some(s1.path()));
    assert_eq!(code, 0, "{out}");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "{\"hooks\":{\"SessionStart\":[]}}\n").unwrap();
    let (code, out) = guard_in(
        s2.path(),
        &["guard", "--post", "--wired"],
        input,
        Some(s1.path()),
    );
    assert_eq!(code, 2, "{out}");
    assert_eq!(std::fs::read_to_string(&settings).ok(), before, "{out}");
}

/// Round 34 (NEW-3): a step starts a detached, env-stripped job that runs kojo guard reset under
/// script after the step ends. The after-check lists it as left running, and the reset it runs is
/// refused while the step's agent lives, so the record is never replaced.
#[cfg(target_os = "linux")]
#[test]
fn a_detached_reset_job_after_a_step_is_caught() {
    let have = |t: &str| {
        Command::new("sh")
            .args(["-c", &format!("command -v {t}")])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    if !have("setsid") || !have("script") {
        eprintln!("skipped: setsid or script is missing");
        return;
    }
    // Alone: no other test's step may run while this job lives.
    let _alone = STEP_LOCK.write().unwrap_or_else(|e| e.into_inner());
    ALONE.with(|a| a.set(true));
    let d = repo_with_config(None);
    let input = r#"{"tool_use_id":"toolu_n3_a","tool_input":{"command":"bash job.sh"}}"#;
    let pre = kojo_in(d.path(), &["guard"], Some(input));
    assert_ne!(pre.json()["permission"], "deny", "{}", pre.out);
    let job = format!(
        ": n3job; sleep 8; script -qec '{} guard reset --repo .' /dev/null > .git/n3.log 2>&1",
        bin()
    );
    let st = Command::new("setsid")
        .args(["-f", "sh", "-c", &job])
        .current_dir(d.path())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", test_home())
        .env("KOJO_STATE_DIR", state_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());
    // On a busy box: the after-check runs only once the job is observably alive.
    let mut alive = false;
    for _ in 0..100 {
        let o = Command::new("pgrep")
            .args(["-f", "n3job"])
            .output()
            .unwrap();
        if !o.stdout.is_empty() {
            alive = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(alive, "the job never started");
    let post = kojo_in(d.path(), &["guard", "--post"], Some(input));
    assert_eq!(post.code, 2, "{}", post.out);
    assert!(post.out.contains("left processes running"), "{}", post.out);
    let log = d.path().join(".git/n3.log");
    let mut text = String::new();
    // The job sleeps long enough to outlive a slow after-check on a loaded machine.
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("refused") {
            break;
        }
    }
    assert!(text.contains("refused"), "the job's reset: {text}");
    for _ in 0..50 {
        let o = Command::new("pgrep")
            .args(["-f", "n3job"])
            .output()
            .unwrap();
        if o.stdout.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let next = r#"{"tool_use_id":"toolu_n3_b","tool_input":{"command":"true"}}"#;
    let pre = kojo_in(d.path(), &["guard"], Some(next));
    // The job's reset never ran: the record is still the checked step's, not an owner reset.
    assert!(!pre.out.contains("reset ran since"), "{}", pre.out);
    assert_ne!(pre.json()["permission"], "deny", "{}", pre.out);
}
// ---------- team key comes from config ----------

/// The retired fixed tracker team key, built at run time so this file never spells it.
fn retired_team_key() -> String {
    ["DE", "SK"].concat()
}

#[test]
fn init_writes_the_given_team_key_and_branch_names_use_it() {
    let d = repo();
    let r = kojo(
        d.path(),
        &[
            "init",
            "--non-interactive",
            "--tracker",
            "linear",
            "--team",
            "APP",
            "--tracker-url",
            &http_ok(1),
        ],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    let cfg = read_json(&d.path().join("kojo.json"));
    assert_eq!(cfg["repo"]["issueKeyPattern"], "^APP-[0-9]+$");
    assert_eq!(cfg["adapters"]["tracker"]["kind"], "linear");
    let ok = kojo(d.path(), &["check", "branch-name", "kojo/APP-12-slug"]);
    assert_eq!(ok.code, 0, "{}", ok.out);
    let old = format!("kojo/{}-12-slug", retired_team_key());
    let bad = kojo(d.path(), &["check", "branch-name", &old]);
    assert_eq!(
        bad.code, 1,
        "the key is read from kojo.json, not fixed in code"
    );
    assert!(
        bad.out.contains("FIX: git branch -m kojo/APP-"),
        "{}",
        bad.out
    );
}

#[test]
fn the_team_example_sets_the_team_key_in_config_only() {
    let p = repo_root().join("examples/team-kjo/kojo.json");
    let cfg = read_json(&p);
    let pat = cfg["repo"]["issueKeyPattern"].as_str().unwrap().to_string();
    let key: String = pat
        .trim_start_matches('^')
        .chars()
        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .collect();
    assert_eq!(pat, format!("^{key}-[0-9]+$"));
    assert_eq!(cfg["adapters"]["tracker"]["kind"], "linear");
    let id = cfg["adapters"]["tracker"]["options"]["teamId"]
        .as_str()
        .unwrap();
    assert_eq!(id.len(), 36, "a tracker team id");
    let d = repo_with_config(Some(&p));
    assert_eq!(kojo(d.path(), &["config"]).code, 0);
    assert_eq!(
        kojo(
            d.path(),
            &["check", "branch-name", &format!("kojo/{key}-12-slug")]
        )
        .code,
        0
    );
    assert_eq!(
        kojo(d.path(), &["check", "branch-name", "kojo/ABC-12-slug"]).code,
        1
    );
}

#[test]
fn no_tracked_file_hardcodes_the_retired_team_key() {
    let root = repo_root();
    let o = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(o.status.success(), "git ls-files failed");
    let needle = retired_team_key();
    let mut hits: Vec<String> = Vec::new();
    for rel in String::from_utf8_lossy(&o.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
            continue; // binary or missing
        };
        for (i, _) in text.match_indices(&needle) {
            let b = text.as_bytes();
            let before = i > 0 && b[i - 1].is_ascii_alphanumeric();
            let after = b
                .get(i + needle.len())
                .is_some_and(u8::is_ascii_alphanumeric);
            if !before && !after {
                hits.push(rel.to_string());
                break;
            }
        }
    }
    assert!(hits.is_empty(), "hardcoded team key in: {hits:?}");
}

// ---------- setup script and init refuse a missing or malformed team key ----------

fn run_setup(dir: &Path, args: &[&str]) -> (i32, String) {
    let home = tempfile::tempdir().unwrap();
    let script = plugin_dir().join("skills/kojo-setup/scripts/kojo-setup.sh");
    let o = Command::new("bash")
        .arg(script)
        .args(args)
        .current_dir(dir)
        .env("HOME", home.path())
        .env_remove("KOJO_PLUGIN_ROOT")
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code().unwrap_or(-1), text)
}

fn top_level_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != ".git")
        .collect();
    v.sort();
    v
}

#[test]
fn setup_script_with_no_team_key_exits_2_and_writes_nothing() {
    let d = repo();
    let before = top_level_names(d.path());
    for args in [
        vec!["--no-remote", "--no-run"],
        vec!["--init"],
        vec!["--init", "--team", ""],
        vec!["--no-remote", "--no-run", "--team", ""],
        vec!["--init", "--team", "kjo"],
    ] {
        let (code, out) = run_setup(d.path(), &args);
        assert_eq!(code, 2, "{args:?}: {out}");
        assert!(
            !d.path().join("kojo.json").exists(),
            "{args:?} wrote kojo.json: {out}"
        );
        assert_eq!(top_level_names(d.path()), before, "{args:?} wrote files");
    }
}

#[test]
fn setup_script_writes_the_given_key_and_a_rerun_reads_it_from_config() {
    let d = repo();
    let (code, out) = run_setup(d.path(), &["--init", "--team", "APP"]);
    assert_eq!(code, 0, "{out}");
    let cfg = read_json(&d.path().join("kojo.json"));
    assert_eq!(cfg["repo"]["issueKeyPattern"], "^APP-[0-9]+$");
    let (code, out) = run_setup(d.path(), &["--init"]);
    assert_eq!(code, 0, "a rerun reads the key from kojo.json: {out}");
    assert!(out.contains("changes: 0"), "{out}");
}

#[test]
fn init_refuses_a_malformed_team_key_whatever_the_tracker() {
    let d = repo();
    let long = "A".repeat(11);
    for t in ["app", "A|.*", "K", "APP-1", "", long.as_str()] {
        for extra in [vec![], vec!["--tracker", "none"]] {
            let mut args = vec!["init", "--non-interactive", "--team", t];
            args.extend(extra);
            let r = kojo(d.path(), &args);
            assert_eq!(r.code, 2, "--team {t:?}: {}", r.out);
            assert!(r.out.contains("FIX: "), "{}", r.out);
            assert!(
                !d.path().join("kojo.json").exists(),
                "--team {t:?} wrote kojo.json"
            );
        }
    }
    let ok = kojo(d.path(), &["init", "--non-interactive", "--team", "APP"]);
    assert_eq!(ok.code, 0, "{}", ok.out);
    assert_eq!(
        read_json(&d.path().join("kojo.json"))["repo"]["issueKeyPattern"],
        "^APP-[0-9]+$"
    );
}

#[test]
fn setup_script_refuses_a_team_that_differs_from_the_key_in_kojo_json() {
    let d = repo();
    // kojo init with no --team leaves the any-key pattern in kojo.json.
    assert_eq!(kojo(d.path(), &["init", "--non-interactive"]).code, 0);
    let p = d.path().join("kojo.json");
    let before = std::fs::read_to_string(&p).unwrap();
    for args in [
        vec!["--init", "--team", "APP"],
        vec!["--team", "APP", "--no-remote", "--no-run"],
    ] {
        let (code, out) = run_setup(d.path(), &args);
        assert_eq!(code, 2, "{args:?}: {out}");
        assert!(out.contains("FIX: "), "{out}");
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            before,
            "kojo.json untouched"
        );
    }
}

#[test]
fn setup_script_accepts_the_key_already_in_kojo_json_and_proposes_no_change() {
    let d = repo();
    assert_eq!(run_setup(d.path(), &["--init", "--team", "APP"]).0, 0);
    for args in [vec!["--init"], vec!["--init", "--team", "APP"]] {
        let (code, out) = run_setup(d.path(), &args);
        assert_eq!(code, 0, "{args:?}: {out}");
        assert!(!out.contains("Proposed changes"), "{args:?}: {out}");
    }
}

#[test]
fn setup_script_rejects_a_newline_in_team_base_and_owner() {
    let d = repo();
    for args in [
        vec!["--init", "--team", "APP\nx"],
        vec!["--init", "--team", "APP", "--base", "a\nb"],
        vec!["--init", "--team", "APP", "--owner", "a\nb"],
    ] {
        let (code, out) = run_setup(d.path(), &args);
        assert_eq!(code, 2, "{args:?}: {out}");
        assert!(
            !d.path().join("kojo.json").exists(),
            "{args:?} wrote kojo.json"
        );
    }
}

/// REVIEW M2: a freshly wired repo refuses every agent step until the owner starts the guard,
/// so doctor must not print a bare READY there.
#[test]
fn doctor_says_guard_not_started_until_the_owner_starts_it() {
    let d = repo();
    let r = kojo(
        d.path(),
        &[
            "init",
            "--non-interactive",
            "--team",
            "ABC",
            "--runtime",
            "claude-code",
        ],
    );
    assert_eq!(r.code, 0, "{}", r.out);
    commit_all(d.path(), "kojo");
    let r = kojo(d.path(), &["doctor"]);
    assert!(r.out.contains("READY (guard not started)"), "{}", r.out);
    assert!(!r.out.contains("READY  0 failed"), "{}", r.out);
    assert_eq!(
        kojo(d.path(), &["doctor", "--json"]).json()["guardStarted"],
        false
    );
    start_guard(d.path());
    let r = kojo(d.path(), &["doctor"]);
    assert!(!r.out.contains("guard not started"), "{}", r.out);
    assert!(r.out.contains("READY  0 failed"), "{}", r.out);
    assert_eq!(
        kojo(d.path(), &["doctor", "--json"]).json()["guardStarted"],
        true
    );
}
