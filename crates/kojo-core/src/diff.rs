//! Minimal line diff (LCS) for "what would change" previews. No external crate.

/// Unified-style diff lines (`  `, `- `, `+ `) with up to `ctx` context lines around changes.
/// Returns (lines, number of changed lines).
pub fn line_diff(old: &str, new: &str, ctx: usize) -> (Vec<String>, usize) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            ops.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if j < m && (i == n || dp[i][j + 1] >= dp[i + 1][j]) {
            ops.push(('+', b[j]));
            j += 1;
        } else {
            ops.push(('-', a[i]));
            i += 1;
        }
    }
    let changed = ops.iter().filter(|(c, _)| *c != ' ').count();
    let keep: Vec<bool> = (0..ops.len())
        .map(|k| {
            let lo = k.saturating_sub(ctx);
            let hi = (k + ctx + 1).min(ops.len());
            ops[lo..hi].iter().any(|(c, _)| *c != ' ')
        })
        .collect();
    let mut out = Vec::new();
    let mut gap = false;
    for (k, (c, l)) in ops.iter().enumerate() {
        if keep[k] {
            out.push(format!("{c} {l}"));
            gap = false;
        } else if !gap {
            out.push("...".to_string());
            gap = true;
        }
    }
    if changed == 0 {
        out.clear();
    }
    (out, changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_counts() {
        let (_, n) = line_diff("a\nb\nc", "a\nb\nc", 1);
        assert_eq!(n, 0);
        let (lines, n) = line_diff("a\nb\nc", "a\nx\nc", 0);
        assert_eq!(n, 2);
        assert!(lines.contains(&"- b".to_string()) && lines.contains(&"+ x".to_string()));
    }
}
