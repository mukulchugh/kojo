//! Plain-line reports with fixed exit codes. Every failure carries one exact `FIX:` line.

use serde::Serialize;
use serde_json::{json, Value};

/// Severity of a config or doctor finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warn,
}

/// One finding: where, what, and the exact next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diag {
    pub level: Level,
    pub path: String,
    pub msg: String,
    pub fix: String,
}

impl Diag {
    pub fn error(path: impl Into<String>, msg: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            level: Level::Error,
            path: path.into(),
            msg: msg.into(),
            fix: fix.into(),
        }
    }
    pub fn warn(path: impl Into<String>, msg: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            level: Level::Warn,
            path: path.into(),
            msg: msg.into(),
            fix: fix.into(),
        }
    }
    pub fn is_error(&self) -> bool {
        self.level == Level::Error
    }
    /// The two printed lines: `ERROR path: msg` (or WARN) and `FIX: ...`.
    pub fn lines(&self) -> [String; 2] {
        let lvl = match self.level {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
        };
        [
            format!("{lvl} {}: {}", self.path, self.msg),
            format!("FIX: {}", self.fix),
        ]
    }
}

/// Output of a gate or command: ordered lines plus a fixed exit code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub code: i32,
    pub lines: Vec<String>,
}

impl Report {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn out(&mut self, s: impl Into<String>) -> &mut Self {
        self.lines.push(s.into());
        self
    }
    pub fn fix(&mut self, s: impl AsRef<str>) -> &mut Self {
        self.lines.push(format!("FIX: {}", s.as_ref()));
        self
    }
    pub fn diag(&mut self, d: &Diag) -> &mut Self {
        for l in d.lines() {
            self.lines.push(l);
        }
        self
    }
    pub fn done(mut self, code: i32) -> Self {
        self.code = code;
        self
    }
    pub fn fixes(&self) -> Vec<&str> {
        self.lines
            .iter()
            .filter_map(|l| l.strip_prefix("FIX: "))
            .collect()
    }
    pub fn text(&self) -> String {
        let mut s = self.lines.join("\n");
        if !s.is_empty() {
            s.push('\n');
        }
        s
    }
    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.code == 0,
            "code": self.code,
            "lines": self.lines.iter().filter(|l| !l.starts_with("FIX: ")).collect::<Vec<_>>(),
            "fixes": self.fixes(),
        })
    }
}

/// Closest candidate by edit distance (ratio >= 0.6), used for "did you mean" hints.
pub fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(&str, f64)> = None;
    for c in candidates {
        let r = ratio(word, c);
        if r >= 0.6 && best.map(|(_, b)| r > b).unwrap_or(true) {
            best = Some((c, r));
        }
    }
    best.map(|(c, _)| c)
}

fn ratio(a: &str, b: &str) -> f64 {
    // Optimal string alignment distance: a swap of two neighbors counts as one edit.
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let max = a.len().max(b.len());
    if max == 0 {
        return 1.0;
    }
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    1.0 - d[a.len()][b.len()] as f64 / max as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_finds_typos() {
        assert_eq!(
            closest("protectedPath", ["protectedPaths", "riskPaths"]),
            Some("protectedPaths")
        );
        assert_eq!(closest("zzz", ["protectedPaths"]), None);
    }

    #[test]
    fn report_collects_fixes() {
        let mut r = Report::new();
        r.out("FAIL x").fix("do y");
        let r = r.done(1);
        assert_eq!(r.fixes(), vec!["do y"]);
        assert_eq!(r.to_json()["ok"], false);
    }
}
