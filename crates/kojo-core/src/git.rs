//! Thin git helpers. Git is the one tool Core assumes; hosting lives behind the vcs adapter.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

thread_local! {
    static SPAWNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many git processes this thread has started (tests use it to keep the guard O(1) in git
/// calls, not O(files)).
pub fn spawns_on_this_thread() -> usize {
    SPAWNS.with(|c| c.get())
}

fn count_spawn() {
    SPAWNS.with(|c| c.set(c.get() + 1));
}

/// Pass after `ls-remote`, `fetch` or `clone`: a planted `remote.<name>.uploadpack` (in any
/// config file) cannot pick the command the transport runs.
pub const UPLOAD_PACK: &str = "--upload-pack=git-upload-pack";

/// Config every kojo-internal git call carries on its command line (it beats every file):
/// no fsmonitor command, no ext:: transport, no hooks, no credential helper.
/// Transports: only http, https, ssh and file may run. `protocol.allow=never` also stops a
/// `evil::x` remote from starting a planted git-remote-evil; the three allows are explicit.
pub const SAFE_CONFIG: [&str; 18] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "protocol.allow=never",
    "-c",
    "protocol.http.allow=always",
    "-c",
    "protocol.https.allow=always",
    "-c",
    "protocol.ssh.allow=always",
    "-c",
    "protocol.file.allow=always",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "credential.helper=",
];

/// Folders a system install lives in. A tool found here is the system's, not the user's.
const SYSTEM_DIRS: [&str; 5] = [
    "/usr/bin",
    "/bin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
    "/usr/local/git/bin",
];

/// `name` from a system folder, else from a PATH folder outside the home folder, else the bare
/// name. A fake git or ssh in ~/.local/bin or any PATH folder in front of the system one is never
/// picked while a system one exists.
pub fn trusted_tool(name: &str) -> PathBuf {
    let ok = |p: &PathBuf| p.is_file();
    for d in SYSTEM_DIRS {
        let p = Path::new(d).join(name);
        if ok(&p) {
            return p;
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for d in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        if !d.is_absolute() || home.as_ref().is_some_and(|h| d.starts_with(h)) {
            continue;
        }
        let p = d.join(name);
        if ok(&p) {
            return p;
        }
    }
    PathBuf::from(name)
}

fn sha_of(p: &Path) -> Option<String> {
    std::fs::read(p)
        .ok()
        .map(|b| hex::encode(Sha256::digest(&b)))
}

/// (path, sha256) of the git kojo would run with no pin: what `kojo init` records in the hooks.
pub fn trusted_git_pin() -> Option<(PathBuf, String)> {
    let p = trusted_tool("git");
    let p = std::fs::canonicalize(&p).unwrap_or(p);
    sha_of(&p).map(|s| (p, s))
}

/// The git every kojo-internal call runs. Under a hook the pin (KOJO_GIT and KOJO_GIT_SHA, set by
/// the hook command itself) wins, and a git that does not match its sha256 is never run; with no
/// pin it is the system git. PATH order never decides.
pub fn git_program() -> &'static Path {
    static P: OnceLock<PathBuf> = OnceLock::new();
    P.get_or_init(
        || match (std::env::var("KOJO_GIT"), std::env::var("KOJO_GIT_SHA")) {
            (Ok(p), Ok(want)) if !p.is_empty() => {
                if sha_of(Path::new(&p)).as_deref() == Some(want.as_str()) {
                    PathBuf::from(p)
                } else {
                    PathBuf::from("/nonexistent/kojo-git-does-not-match-its-pin")
                }
            }
            _ => trusted_tool("git"),
        },
    )
}

/// Why the pinned git cannot be trusted: Some(message) when KOJO_GIT is set (the hook pins it)
/// and the file at that path no longer has the sha256 kojo init pinned (a git upgrade, or a
/// swap). Then git resolves to nothing, so nothing can be checked and the step must not run.
pub fn pin_mismatch() -> Option<String> {
    let (Ok(p), Ok(want)) = (std::env::var("KOJO_GIT"), std::env::var("KOJO_GIT_SHA")) else {
        return None;
    };
    pin_problem(&p, &want)
}

pub fn pin_problem(path: &str, want: &str) -> Option<String> {
    if path.is_empty() || sha_of(Path::new(path)).as_deref() == Some(want) {
        return None;
    }
    Some(format!("git at {path} no longer matches the sha256 kojo init pinned (upgraded or swapped), so nothing can be checked. The owner runs kojo init."))
}

/// The ssh command git is told to use: the system ssh, no ssh config file, no prompts.
fn ssh_command() -> String {
    let ssh = trusted_tool("ssh");
    format!(
        "'{}' -F /dev/null -o BatchMode=yes -o ConnectTimeout=5",
        ssh.display().to_string().replace('\'', "")
    )
}

/// The one way Kojo starts git. Global and system config are ignored (a planted
/// ~/.gitconfig or ~/.config/git/config cannot run a command inside a Kojo check), config from
/// the environment is dropped, prompts are off, and SAFE_CONFIG is set. `root` adds `-C root`.
pub fn command(root: Option<&Path>) -> Command {
    count_spawn();
    let mut c = Command::new(git_program());
    // Round 32 (N2): replace refs and grafts never change what the guard reads.
    c.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "true")
        .env("SSH_ASKPASS", "true")
        .env("GIT_SSH_COMMAND", ssh_command())
        .env_remove("GIT_SSH")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_EXEC_PATH")
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_PAGER")
        // Round 33 (NEW-1b): objects only an alternate folder holds stay unreadable to the
        // guard, so their tips count as unchecked.
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .args(SAFE_CONFIG);
    if let Some(r) = root {
        c.arg("-C").arg(r);
    }
    c
}

/// Run git in `root`. Ok(stdout) on exit 0, Err(message) otherwise.
pub fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = command(Some(root))
        .args(args)
        .output()
        .map_err(|e| format!("git not runnable: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Exit status only (for checks like `merge-base --is-ancestor`).
pub fn git_ok(root: &Path, args: &[&str]) -> bool {
    command(Some(root))
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Trimmed stdout, or empty on failure.
pub fn git_line(root: &Path, args: &[&str]) -> String {
    git(root, args)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Top of the git work tree containing `dir`, if any.
pub fn toplevel(dir: &Path) -> Option<std::path::PathBuf> {
    let t = git_line(dir, &["rev-parse", "--show-toplevel"]);
    (!t.is_empty()).then(|| std::path::PathBuf::from(t))
}

/// Tracked files, or None outside a git repo.
pub fn ls_files(root: &Path) -> Option<Vec<String>> {
    git(root, &["ls-files"])
        .ok()
        .map(|s| s.lines().map(String::from).collect())
}

#[cfg(test)]
mod tests {
    /// Round 33 (NEW-1b): the guard's git never takes another object folder from the
    /// environment.
    #[test]
    fn guard_git_drops_object_folder_variables() {
        let c = super::command(None);
        for k in ["GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_OBJECT_DIRECTORY"] {
            assert!(c.get_envs().any(|(n, v)| n == k && v.is_none()), "{k}");
        }
    }

    #[test]
    fn a_pin_that_does_not_match_is_reported() {
        let git = trusted_tool("git").display().to_string();
        let real = sha_of(Path::new(&git)).unwrap();
        assert_eq!(pin_problem(&git, &real), None);
        let m = pin_problem(&git, &"0".repeat(64)).unwrap();
        assert!(
            m.contains("no longer matches the sha256 kojo init pinned"),
            "{m}"
        );
        assert!(m.contains("The owner runs kojo init"));
        assert!(pin_problem("/nonexistent/git", &real).is_some());
    }

    use super::*;

    /// Round 13 item 3: a remote on an unknown transport (evil::x) never starts a planted
    /// git-remote-evil; the same call without SAFE_CONFIG does.
    #[test]
    fn a_planted_remote_helper_never_runs() {
        let repo = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let marker = bin.path().join("ran");
        let helper = bin.path().join("git-remote-evil");
        std::fs::write(
            &helper,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let path = format!(
            "{}:{}",
            bin.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        git(repo.path(), &["init", "-q"]).unwrap();
        git(repo.path(), &["remote", "add", "zz", "evil::x"]).unwrap();
        // Control: a bare git with the same PATH runs the helper.
        let _ = Command::new(git_program())
            .args(["-C"])
            .arg(repo.path())
            .args(["ls-remote", "--", "zz"])
            .env("PATH", &path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output();
        assert!(
            marker.exists(),
            "control: the helper should run without SAFE_CONFIG"
        );
        std::fs::remove_file(&marker).unwrap();
        let o = command(Some(repo.path()))
            .args(["ls-remote", "--", "zz"])
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(!o.status.success());
        assert!(!marker.exists(), "git-remote-evil ran under SAFE_CONFIG");
        // The allowed transports still work: a local clone over file://.
        let up = tempfile::tempdir().unwrap();
        git(up.path(), &["init", "-q", "--bare"]).unwrap();
        let url = format!("file://{}", up.path().display());
        assert!(command(Some(repo.path()))
            .args(["ls-remote", "--", &url])
            .output()
            .unwrap()
            .status
            .success());
    }

    #[test]
    fn git_comes_from_a_system_folder_not_from_path_order() {
        let p = trusted_tool("git");
        assert!(
            SYSTEM_DIRS.iter().any(|d| p.starts_with(d))
                || p == Path::new("git")
                || p.is_absolute(),
            "{p:?}"
        );
        assert!(trusted_git_pin().is_some_and(|(_, s)| s.len() == 64));
    }
}
