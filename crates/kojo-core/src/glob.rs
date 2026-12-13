//! Repo-relative globs: validation, brace expansion, matching and filesystem lookup.

use regex::Regex;
use std::path::Path;
use walkdir::WalkDir;

/// Why a glob is malformed, or None when it is fine.
pub fn glob_problem(g: &str) -> Option<&'static str> {
    if g.trim().is_empty() {
        return Some("empty glob");
    }
    if g.starts_with('!') {
        return Some("negated globs are not allowed, list only what matches");
    }
    if g.starts_with('~') || g.starts_with('/') {
        return Some("must be repo-relative (no leading / or ~)");
    }
    if g.contains('\\') {
        return Some("use forward slashes, no backslashes");
    }
    if g.contains("//") {
        return Some("empty path segment (//)");
    }
    if g.contains("***") {
        return Some("*** is not valid, use ** for any depth");
    }
    if has_dotdot(g) {
        return Some("no .. segments");
    }
    let mut depth: i32 = 0;
    for ch in g.chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return Some("unbalanced braces");
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Some("unbalanced braces");
    }
    let mut in_cls = false;
    for ch in g.chars() {
        if ch == '[' && !in_cls {
            in_cls = true;
        } else if ch == ']' && in_cls {
            in_cls = false;
        }
    }
    if in_cls {
        return Some("unclosed [ character class");
    }
    if g.contains("[]") {
        return Some("empty [] character class");
    }
    if g.contains("{}") || g.contains("{,") || g.contains(",}") || g.contains(",,") {
        return Some("empty brace alternative");
    }
    let b = g.as_bytes();
    for i in 0..b.len().saturating_sub(1) {
        if b[i] == b'*' && b[i + 1] == b'*' {
            let before = if i == 0 { None } else { Some(b[i - 1]) };
            let after = b.get(i + 2).copied();
            if before.is_some_and(|c| c != b'/' && c != b'*')
                || after.is_some_and(|c| c != b'/' && c != b'*')
            {
                return Some("** must be a whole path segment");
            }
        }
    }
    None
}

/// True when any path segment is `..`.
pub fn has_dotdot(p: &str) -> bool {
    p.split('/').any(|s| s == "..")
}

/// Expand the first innermost `{a,b}` group recursively: `src/*.{ts,tsx}` -> two globs.
pub fn expand_braces(g: &str) -> Vec<String> {
    let bytes = g.as_bytes();
    let mut open = None;
    for (i, &c) in bytes.iter().enumerate() {
        if c == b'{' {
            open = Some(i);
        } else if c == b'}' {
            if let Some(o) = open {
                let inner = &g[o + 1..i];
                let mut out = Vec::new();
                for alt in inner.split(',') {
                    out.extend(expand_braces(&format!("{}{}{}", &g[..o], alt, &g[i + 1..])));
                }
                return out;
            }
        }
    }
    vec![g.to_string()]
}

/// Compile one brace-free glob into an anchored regex. `**/` matches zero or more dirs.
pub fn glob_regex(g: &str) -> Regex {
    let mut g = g.trim().trim_matches('`').trim_end().to_string();
    if g.ends_with('/') {
        g.push_str("**");
    }
    let chars: Vec<char> = g.chars().collect();
    let mut rx = String::from("^");
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '*' && chars.get(i + 1) == Some(&'*') {
            if chars.get(i + 2) == Some(&'/') {
                rx.push_str("(?:.*/)?");
                i += 3;
            } else {
                rx.push_str(".*");
                i += 2;
            }
            continue;
        }
        match c {
            '*' => rx.push_str("[^/]*"),
            '?' => rx.push_str("[^/]"),
            '[' => {
                if let Some(end) = chars[i + 1..].iter().position(|&x| x == ']') {
                    let body: String = chars[i + 1..i + 1 + end].iter().collect();
                    let body = body
                        .strip_prefix('!')
                        .map(|b| format!("^{b}"))
                        .unwrap_or(body);
                    rx.push('[');
                    rx.push_str(&body.replace('\\', "\\\\"));
                    rx.push(']');
                    i += end + 2;
                    continue;
                }
                rx.push_str("\\[");
            }
            _ => rx.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    rx.push('$');
    Regex::new(&rx).unwrap_or_else(|_| Regex::new("^\\z.never$").expect("static regex"))
}

/// A compiled list of globs (braces expanded).
#[derive(Debug, Clone, Default)]
pub struct GlobSet {
    rxs: Vec<Regex>,
}

impl GlobSet {
    pub fn new<'a>(globs: impl IntoIterator<Item = &'a str>) -> Self {
        let rxs = globs
            .into_iter()
            .flat_map(expand_braces)
            .map(|v| glob_regex(&v))
            .collect();
        Self { rxs }
    }
    pub fn is_match(&self, path: &str) -> bool {
        self.rxs.iter().any(|r| r.is_match(path))
    }
    pub fn is_empty(&self) -> bool {
        self.rxs.is_empty()
    }
}

/// Repo-relative paths (files and dirs) on disk, for "does this glob match anything" checks.
pub struct FsIndex {
    root: std::path::PathBuf,
    paths: Vec<String>,
}

const SKIP_DIRS: [&str; 5] = [".git", "node_modules", "target", ".venv", "__pycache__"];

impl FsIndex {
    pub fn build(root: &Path) -> Self {
        let mut paths = Vec::new();
        let walker = WalkDir::new(root)
            .min_depth(1)
            .into_iter()
            .filter_entry(|e| {
                !(e.file_type().is_dir() && SKIP_DIRS.iter().any(|s| e.file_name() == *s))
            });
        for e in walker.flatten() {
            if let Ok(rel) = e.path().strip_prefix(root) {
                paths.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        Self {
            root: root.to_path_buf(),
            paths,
        }
    }
    /// True when the glob matches at least one path. `dir/**` also matches the dir itself.
    pub fn matches(&self, g: &str) -> bool {
        for v in expand_braces(g) {
            if let Some(dir) = v.strip_suffix("/**") {
                if self.root.join(dir).is_dir() {
                    return true;
                }
            }
            let rx = glob_regex(&v);
            if self.paths.iter().any(|p| rx.is_match(p)) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems() {
        assert_eq!(glob_problem("src/**/*.ts"), None);
        assert!(glob_problem("/abs").is_some());
        assert!(glob_problem("a/../b").is_some());
        assert!(glob_problem("a**b").is_some());
        assert!(glob_problem("{a,b").is_some());
        assert!(glob_problem("a/{,b}").is_some());
        assert!(glob_problem("!x").is_some());
    }

    #[test]
    fn matching() {
        let s = GlobSet::new(["**/*.{ts,tsx}", "docs/**", "kojo.json"]);
        assert!(s.is_match("a/b/c.tsx"));
        assert!(s.is_match("c.ts"));
        assert!(s.is_match("docs/x/y.md"));
        assert!(s.is_match("kojo.json"));
        assert!(!s.is_match("a/kojo.json"));
        assert!(!s.is_match("a.js"));
        assert!(GlobSet::new(["src/*.[ch]"]).is_match("src/a.c"));
        assert!(!GlobSet::new(["src/*"]).is_match("src/a/b"));
    }

    #[test]
    fn braces() {
        assert_eq!(expand_braces("a.{x,y}"), vec!["a.x", "a.y"]);
        assert_eq!(expand_braces("{a,b}/{c,d}").len(), 4);
    }
}
