//! End-to-end tests of `kojo sandbox`.
#![cfg(unix)]

use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::Value;

fn kojo(root: &Path, args: &[&str]) -> Output {
    let (verb, rest) = args.split_first().unwrap();
    Command::new(env!("CARGO_BIN_EXE_kojo"))
        .args(["sandbox", verb, "--root"])
        .arg(root)
        .args(rest)
        .current_dir(root.parent().unwrap())
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

fn alive(pid: &str) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", pid.trim()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

fn config(dir: &Path, options: Value) -> String {
    let path = dir.join("kojo.json");
    let cfg =
        serde_json::json!({"adapters": {"environment": {"kind": "custom", "options": options}}});
    std::fs::write(&path, cfg.to_string()).unwrap();
    path.display().to_string()
}

#[test]
fn a_server_started_by_a_step_lives_until_teardown() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let pid_file = t.path().join("pid");
    let open = kojo(&root, &["open", "--run", "r"]);
    let dir = String::from_utf8_lossy(&open.stdout).trim().to_string();
    assert!(Path::new(&dir).is_dir(), "{open:?}");

    // The step starts a server with `kojo sandbox start`, leaves an orphan and exits.
    let step = format!(
        "{kojo} sandbox start --root {root} --run r -- sh -c 'echo $$ > {pid}; exec sleep 60' && \
         sleep 60 & while [ ! -s {pid} ]; do sleep 0.05; done; exit 3",
        kojo = env!("CARGO_BIN_EXE_kojo"),
        root = root.display(),
        pid = pid_file.display(),
    );
    let out = kojo(&root, &["exec", "--run", "r", "--", "sh", "-c", &step]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    assert!(alive(&pid), "the server outlives the step");

    // The test machine's own disk use must not decide the outcome.
    let cfg = config(t.path(), serde_json::json!({"maxDiskPercent": 100}));
    let out = kojo(
        &root,
        &[
            "teardown",
            "--run",
            "r",
            "--config",
            &cfg,
            "--reason",
            "post-merge",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(json(&out)["ok"], true);
    assert_eq!(json(&out)["remaining"]["processes"], 0);
    assert!(!alive(&pid), "teardown stops the server");
    assert!(!Path::new(&dir).exists());
}

#[test]
fn warm_fills_the_cache_or_falls_back_or_fails() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let run = |line: &str| kojo(&root, &line.split(' ').collect::<Vec<_>>());
    let warm = |command: &str, fallback: bool| {
        let options = serde_json::json!({"warmSnapshotId": "s", "cacheKey": "k", "cachePaths": ["a/b"],
            "preWarmCommand": command, "fallbackToColdBoot": fallback});
        let path = config(t.path(), options);
        run(&format!("warm --run r --config {path}"))
    };
    let cached = || run("exec --run r -- sh -c cat<$KOJO_CACHE_DIR/a/b/x").stdout;
    let out = json(&warm("echo noise; echo hit > $KOJO_CACHE_DIR/a/b/x", false));
    assert_eq!(out["ok"], true);
    assert_eq!(out["bootMode"], "warm");
    assert_eq!(cached(), b"hit\n");
    for (fallback, code, mode) in [(true, 0, "cold-fallback".into()), (false, 1, Value::Null)] {
        let out = warm("exit 3", fallback);
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert_eq!(json(&out)["bootMode"], mode);
        assert_ne!(cached(), b"hit\n", "a failed cache is not offered");
    }
    // An unsafe command is refused, not treated as a failed warm start.
    assert_eq!(warm("git push", true).status.code(), Some(1));
    config(t.path(), serde_json::json!({}));
    let out = run("warm --run r2");
    assert_eq!(json(&out)["bootMode"], "cold", "{out:?}");
}

#[test]
fn a_step_over_its_timeout_exits_124() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let cfg = config(t.path(), serde_json::json!({"killGraceSeconds": 1}));
    let out = kojo(
        &root,
        &[
            "exec",
            "--run",
            "r",
            "--config",
            &cfg,
            "--timeout-seconds",
            "1",
            "--",
            "sleep",
            "60",
        ],
    );
    assert_eq!(out.status.code(), Some(124), "{out:?}");
}

#[test]
fn teardown_and_gc_use_the_configured_limits() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let cfg = config(
        t.path(),
        serde_json::json!({"maxScratchDirs": 1, "maxDiskPercent": 100}),
    );
    for run in ["a", "b"] {
        kojo(&root, &["open", "--run", run]);
        let out = kojo(
            &root,
            &[
                "teardown",
                "--run",
                run,
                "--config",
                &cfg,
                "--reason",
                "step-failed",
            ],
        );
        assert_eq!(json(&out)["remaining"]["scratchDirs"], 1, "{out:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!root.join("a").exists() && root.join("b").exists());
    let out = kojo(&root, &["gc", "--config", &cfg]);
    assert_eq!(json(&out)["removed"], serde_json::json!([]), "{out:?}");
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn gc_reports_a_folder_it_cannot_delete_and_exits_1() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    let options = serde_json::json!({"idleTtlMinutes": 0, "maxDiskPercent": 100});
    let cfg = config(t.path(), options);
    kojo(&root, &["open", "--run", "stuck"]);
    let lock = |mode| {
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    // A read-only root lets the folder be emptied but not removed.
    lock(0o555);
    std::thread::sleep(Duration::from_millis(20));
    let out = kojo(&root, &["gc", "--config", &cfg]);
    lock(0o755);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(json(&out)["ok"], false);
    assert_eq!(json(&out)["removed"], serde_json::json!([]));
    let why = json(&out)["error"].as_str().unwrap().to_string();
    assert!(
        why.starts_with("cannot delete ") && why.contains("stuck"),
        "{why}"
    );
}

#[test]
fn bad_input_is_refused_without_deleting_anything() {
    let t = tempfile::tempdir().unwrap();
    let foreign = t.path().join("work");
    std::fs::create_dir(&foreign).unwrap();
    std::fs::write(foreign.join("file"), "x").unwrap();
    let out = kojo(&foreign, &["gc"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(foreign.join("file").is_file());

    let root = t.path().join("root");
    for args in [
        &["teardown", "--run", "../work", "--reason", "post-merge"][..],
        &["teardown", "--run", "r", "--reason", "because"],
        &["gc", "--config", "/no/such/kojo.json"],
    ] {
        let out = kojo(&root, args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
    }
    // Without `--` there is no step to run.
    let out = kojo(&root, &["exec", "--run", "r", "true"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}

/// KJO-52 (B2): a marked root and run folder must not make the guard's state deletable.
#[test]
fn a_root_that_overlaps_the_guard_state_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let moved = t.path().join("moved");
    let states = [home.join(".local/state/kojo/guard"), moved.join("guard")];
    for state in &states {
        std::fs::create_dir_all(state).unwrap();
        std::fs::write(state.join("key"), "k").unwrap();
    }
    // What an agent would plant: markers that make these folders look like a root and a run.
    let local = home.join(".local");
    for root in [&local, &local.join("state"), t.path()] {
        std::fs::write(root.join(".kojo-sandbox"), "kojo sandbox root\n").unwrap();
    }
    for run in [local.join("state"), local.join("state/kojo"), moved.clone()] {
        std::fs::create_dir(run.join(".kojo-run")).unwrap();
    }
    std::os::unix::fs::symlink(&local, t.path().join("link")).unwrap();
    let options = serde_json::json!({"idleTtlMinutes": 0, "maxDiskPercent": 100});
    let cfg = config(t.path(), options);
    std::thread::sleep(Duration::from_millis(20));

    let root = |p: &Path| p.display().to_string();
    let refused = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_kojo"))
            .arg("sandbox")
            .args(args)
            .args(["--config", &cfg])
            .env("HOME", &home)
            .env("KOJO_STATE_DIR", &states[1])
            .env_remove("XDG_STATE_HOME")
            .current_dir(&home)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(why.contains("the guard's state folder"), "{args:?} {why}");
        for state in &states {
            assert!(state.join("key").is_file(), "{args:?}");
        }
    };
    let end = ["--reason", "post-merge"];
    for (dir, run) in [
        (root(&local), "state"),
        (root(&local.join("state")), "kojo"),
        (".local".to_string(), "state"),
        ("new/../.local".to_string(), "state"),
        (root(&t.path().join("link")), "state"),
        (root(t.path()), "moved"),
    ] {
        refused(&[&["teardown", "--root", &dir, "--run", run], &end[..]].concat());
        refused(&["gc", "--root", &dir]);
    }
    // HOME is moved here, but the account's own state folder stays off limits.
    let homes = kojo_core::post_guard::account_homes;
    assert!(homes(true).len() > homes(false).len(), "root covers others");
    let state = homes(false)[0].join(".local/state/kojo/no-such-root");
    refused(&["gc", "--root", &root(&state)]);
    assert!(!state.exists());

    let inside = states[1].join("new");
    refused(&["open", "--root", &root(&inside), "--run", "r"]);
    assert!(!inside.exists(), "a refused root is not created");
}
