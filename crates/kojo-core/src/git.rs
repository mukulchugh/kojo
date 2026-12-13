//! Thin git helpers. Git is the one tool Core assumes; hosting lives behind the vcs adapter.

use std::path::Path;
use std::process::Command;

/// Run git in `root`. Ok(stdout) on exit 0, Err(message) otherwise.
pub fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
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
    Command::new("git")
        .arg("-C")
        .arg(root)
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
