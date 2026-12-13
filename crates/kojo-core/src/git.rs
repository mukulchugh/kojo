//! Thin git helpers. Git is the one tool Core assumes; hosting lives behind the vcs adapter.

use std::path::Path;
use std::process::Command;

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
pub const SAFE_CONFIG: [&str; 8] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "credential.helper=",
];

/// The one way Kojo starts git. Global and system config are ignored (a planted
/// ~/.gitconfig or ~/.config/git/config cannot run a command inside a Kojo check), config from
/// the environment is dropped, prompts are off, and SAFE_CONFIG is set. `root` adds `-C root`.
pub fn command(root: Option<&Path>) -> Command {
    count_spawn();
    let mut c = Command::new("git");
    c.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "true")
        .env("SSH_ASKPASS", "true")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=5",
        )
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_EXEC_PATH")
        .env_remove("GIT_EXTERNAL_DIFF")
        .env_remove("GIT_PAGER")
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
