//! A small shell splitter for the guard and the gate-command validator.
//!
//! It is not a full shell. It splits a command line into simple commands (argv, leading
//! assignments, redirects), strips quotes and escapes, and recurses into the places a
//! second command can hide: command substitution, backticks, subshells, process
//! substitution, `sh -c`, `eval`, `env -S` and wrapper commands such as `sudo`,
//! `env`, `timeout` and `xargs`. Anything it cannot follow is still scanned raw by the caller.

/// One redirect: operator and target word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub op: String,
    pub target: String,
}

impl Redirect {
    /// True for redirects that write to the target.
    pub fn writes(&self) -> bool {
        matches!(self.op.as_str(), ">" | ">>" | ">|" | "&>" | "&>>" | "<>")
    }
}

/// One simple command after quote removal and wrapper unwrapping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimpleCmd {
    /// Leading NAME=value assignments.
    pub assigns: Vec<String>,
    pub argv: Vec<String>,
    pub redirects: Vec<Redirect>,
}

impl SimpleCmd {
    /// Basename of argv[0], or "" for a command with no words.
    pub fn name(&self) -> &str {
        self.argv.first().map(|a| basename(a)).unwrap_or("")
    }
    /// The command as one line: basename, then the other words, space separated.
    pub fn line(&self) -> String {
        let mut v: Vec<&str> = vec![self.name()];
        v.extend(self.argv.iter().skip(1).map(String::as_str));
        v.join(" ")
    }
}

/// Last path component of a word (so /usr/bin/gh is gh).
pub fn basename(w: &str) -> &str {
    w.rsplit('/').next().unwrap_or(w)
}

/// Deepest nesting the splitter follows. Deeper input becomes a "<too-deep>" command.
pub const MAX_DEPTH: usize = 8;
/// Longest input the splitter reads (bytes). Longer input becomes a "<too-long>" command.
pub const MAX_LEN: usize = 64 * 1024;

/// Every simple command in `src`, nested ones included, in reading order.
pub fn parse(src: &str) -> Vec<SimpleCmd> {
    let mut out = Vec::new();
    parse_into(src, 0, &mut out);
    out
}

fn marker(m: &str) -> SimpleCmd {
    SimpleCmd {
        argv: vec![m.to_string()],
        ..SimpleCmd::default()
    }
}

/// Text inside a balanced (...) starting after the opening paren at chars[start].
fn take_parens(chars: &[char], start: usize) -> (String, usize) {
    let mut depth = 1;
    let mut i = start;
    let mut s = String::new();
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                s.push(c);
                if let Some(n) = chars.get(i + 1) {
                    s.push(*n);
                }
                i += 2;
                continue;
            }
            '\'' => {
                s.push(c);
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    s.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    s.push('\'');
                }
            }
            '"' => {
                s.push(c);
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        s.push(chars[i]);
                        i += 1;
                    }
                    s.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    s.push('"');
                }
            }
            '(' => {
                depth += 1;
                s.push(c);
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (s, i + 1);
                }
                s.push(c);
            }
            _ => s.push(c),
        }
        i += 1;
    }
    (s, i)
}

/// Text up to the next unescaped backtick, starting after the opening one.
fn take_backticks(chars: &[char], start: usize) -> (String, usize) {
    let mut i = start;
    let mut s = String::new();
    while i < chars.len() {
        match chars[i] {
            '\\' if i + 1 < chars.len() => {
                s.push(chars[i + 1]);
                i += 2;
            }
            '`' => return (s, i + 1),
            c => {
                s.push(c);
                i += 1;
            }
        }
    }
    (s, i)
}

struct Builder {
    cmd: SimpleCmd,
    word: String,
    in_word: bool,
    pending: Option<String>,
    done: Vec<SimpleCmd>,
}

impl Builder {
    fn finish_word(&mut self) {
        if !self.in_word {
            return;
        }
        let w = std::mem::take(&mut self.word);
        self.in_word = false;
        match self.pending.take() {
            Some(op) => self.cmd.redirects.push(Redirect { op, target: w }),
            None => self.cmd.argv.push(w),
        }
    }
    fn finish_cmd(&mut self) {
        self.finish_word();
        self.pending = None;
        let c = std::mem::take(&mut self.cmd);
        if !c.argv.is_empty() || !c.redirects.is_empty() {
            self.done.push(c);
        }
    }
}

fn parse_into(src: &str, depth: usize, out: &mut Vec<SimpleCmd>) {
    if depth > MAX_DEPTH {
        out.push(marker("<too-deep>"));
        return;
    }
    if src.len() > MAX_LEN {
        out.push(marker("<too-long>"));
        return;
    }
    let chars: Vec<char> = src.chars().collect();
    let mut b = Builder {
        cmd: SimpleCmd::default(),
        word: String::new(),
        in_word: false,
        pending: None,
        done: Vec::new(),
    };
    let mut nested: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\\' => {
                if let Some(n) = next {
                    if n != '\n' {
                        b.word.push(n);
                        b.in_word = true;
                    }
                }
                i += 2;
                continue;
            }
            '\'' => {
                b.in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    b.word.push(chars[i]);
                    i += 1;
                }
            }
            '"' => {
                b.in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    let d = chars[i];
                    if d == '\\' && i + 1 < chars.len() {
                        let e = chars[i + 1];
                        if matches!(e, '$' | '`' | '"' | '\\' | '\n') {
                            if e != '\n' {
                                b.word.push(e);
                            }
                            i += 2;
                            continue;
                        }
                        b.word.push(d);
                    } else if d == '$' && chars.get(i + 1) == Some(&'(') {
                        let (inner, end) = take_parens(&chars, i + 2);
                        nested.push(inner);
                        b.word.push_str("$SUBST");
                        i = end;
                        continue;
                    } else if d == '`' {
                        let (inner, end) = take_backticks(&chars, i + 1);
                        nested.push(inner);
                        b.word.push_str("$SUBST");
                        i = end;
                        continue;
                    } else {
                        b.word.push(d);
                    }
                    i += 1;
                }
            }
            '$' if next == Some('(') => {
                let (inner, end) = take_parens(&chars, i + 2);
                nested.push(inner);
                b.word.push_str("$SUBST");
                b.in_word = true;
                i = end;
                continue;
            }
            '$' if next == Some('\'') => {
                // ANSI-C quoting: keep the body, minus simple escapes.
                b.in_word = true;
                i += 2;
                while i < chars.len() && chars[i] != '\'' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    b.word.push(chars[i]);
                    i += 1;
                }
            }
            '`' => {
                let (inner, end) = take_backticks(&chars, i + 1);
                nested.push(inner);
                b.word.push_str("$SUBST");
                b.in_word = true;
                i = end;
                continue;
            }
            ' ' | '\t' | '\r' => b.finish_word(),
            '\n' | ';' => b.finish_cmd(),
            '#' if !b.in_word => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '&' => {
                if next == Some('>') {
                    b.finish_word();
                    if chars.get(i + 2) == Some(&'>') {
                        b.pending = Some("&>>".into());
                        i += 3;
                    } else {
                        b.pending = Some("&>".into());
                        i += 2;
                    }
                    continue;
                }
                b.finish_cmd();
                if next == Some('&') {
                    i += 1;
                }
            }
            '|' => {
                b.finish_cmd();
                if next == Some('|') || next == Some('&') {
                    i += 1;
                }
            }
            '(' => {
                b.finish_cmd();
                let (inner, end) = take_parens(&chars, i + 1);
                nested.push(inner);
                i = end;
                continue;
            }
            ')' => b.finish_cmd(),
            '<' | '>' => {
                if next == Some('(') {
                    b.finish_word();
                    let (inner, end) = take_parens(&chars, i + 2);
                    nested.push(inner);
                    b.word.push_str("$SUBST");
                    b.in_word = true;
                    i = end;
                    continue;
                }
                if b.in_word && !b.word.is_empty() && b.word.chars().all(|d| d.is_ascii_digit()) {
                    b.word.clear();
                    b.in_word = false;
                }
                b.finish_word();
                let (op, len) = match (c, next, chars.get(i + 2).copied()) {
                    ('>', Some('>'), _) => (">>", 2),
                    ('>', Some('|'), _) => (">|", 2),
                    ('>', Some('&'), _) => (">&", 2),
                    ('<', Some('<'), Some('<')) => ("<<<", 3),
                    ('<', Some('<'), _) => ("<<", 2),
                    ('<', Some('>'), _) => ("<>", 2),
                    ('<', Some('&'), _) => ("<&", 2),
                    ('>', _, _) => (">", 1),
                    _ => ("<", 1),
                };
                b.pending = Some(op.to_string());
                i += len;
                continue;
            }
            _ => {
                b.word.push(c);
                b.in_word = true;
            }
        }
        i += 1;
    }
    b.finish_cmd();
    for c in b.done {
        expand(c, depth, out);
    }
    for n in nested {
        parse_into(&n, depth + 1, out);
    }
}

const RESERVED: [&str; 16] = [
    "!", "{", "}", "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "time",
    "exec", "builtin", "coproc",
];
const SHELLS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "fish", "busybox",
];

fn is_assign(w: &str) -> bool {
    let Some((k, _)) = w.split_once('=') else {
        return false;
    };
    !k.is_empty()
        && k.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Number of words after a wrapper's name that belong to the wrapper (flags and values).
fn wrapper_skip(name: &str, rest: &[String]) -> Option<usize> {
    let takes_value: &[&str] = match name {
        "sudo" | "doas" => &["-u", "-g", "-C", "-h", "-p", "-U", "-r", "-t", "-D", "-R"],
        "env" => &["-u", "-C", "--unset", "--chdir"],
        "nice" => &["-n", "--adjustment"],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        "xargs" => &[
            "-I",
            "-L",
            "-n",
            "-P",
            "-d",
            "-E",
            "-s",
            "-a",
            "--arg-file",
            "--delimiter",
        ],
        "stdbuf" => &["-i", "-o", "-e"],
        "ionice" => &["-c", "-n", "-p"],
        "command" | "nohup" | "setsid" | "unbuffer" | "caffeinate" | "watch" | "chronic" => &[],
        _ => return None,
    };
    let mut i = 0;
    while i < rest.len() {
        let w = &rest[i];
        if name == "env" && is_assign(w) {
            i += 1;
            continue;
        }
        if w == "--" {
            i += 1;
            break;
        }
        if !w.starts_with('-') || w == "-" {
            break;
        }
        if takes_value.contains(&w.as_str()) {
            i += 2;
        } else {
            i += 1;
        }
    }
    if name == "timeout" && i < rest.len() {
        i += 1; // the duration
    }
    Some(i)
}

fn expand(mut c: SimpleCmd, depth: usize, out: &mut Vec<SimpleCmd>) {
    loop {
        while c.argv.first().is_some_and(|w| is_assign(w)) {
            let w = c.argv.remove(0);
            c.assigns.push(w);
        }
        let Some(first) = c.argv.first().cloned() else {
            break;
        };
        let name = basename(&first).to_string();
        if RESERVED.contains(&name.as_str()) {
            c.argv.remove(0);
            continue;
        }
        if name == "env" {
            for (pos, w) in c.argv.iter().enumerate() {
                let s = if w == "-S" || w == "--split-string" {
                    c.argv.get(pos + 1).cloned()
                } else if let Some(v) = w.strip_prefix("--split-string=") {
                    Some(v.to_string())
                } else if w.starts_with("-S") && w.len() > 2 {
                    Some(w[2..].to_string())
                } else {
                    None
                };
                if let Some(s) = s {
                    parse_into(&s, depth + 1, out);
                }
            }
        }
        if let Some(n) = wrapper_skip(&name, &c.argv[1..]) {
            out.push(SimpleCmd {
                assigns: c.assigns.clone(),
                argv: vec![first.clone()],
                redirects: Vec::new(),
            });
            c.argv.drain(..=n.min(c.argv.len() - 1));
            continue;
        }
        break;
    }
    let name = c.name().to_string();
    if SHELLS.contains(&name.as_str()) {
        let mut it = c.argv.iter().skip(1);
        while let Some(w) = it.next() {
            if w.starts_with('-') && !w.starts_with("--") && w.contains('c') {
                if let Some(script) = it.next() {
                    parse_into(script, depth + 1, out);
                }
                break;
            }
        }
    }
    nested_commands(&c, depth, out);
    if name == "eval" && c.argv.len() > 1 {
        parse_into(&c.argv[1..].join(" "), depth + 1, out);
    }
    if !c.argv.is_empty() || !c.redirects.is_empty() || !c.assigns.is_empty() {
        out.push(c);
    }
}

/// Commands that another command runs: ssh's remote command, su/script -c, git rebase -x and
/// --exec, git bisect run and git submodule foreach. Each is checked like a top-level command.
fn nested_commands(c: &SimpleCmd, depth: usize, out: &mut Vec<SimpleCmd>) {
    let rest: &[String] = c.argv.get(1..).unwrap_or(&[]);
    match c.name() {
        "ssh" => {
            let takes = [
                "-p", "-i", "-l", "-o", "-F", "-J", "-L", "-R", "-D", "-b", "-c", "-e", "-m", "-O",
                "-Q", "-S", "-w", "-W", "-E", "-B", "-I",
            ];
            let mut i = 0;
            while i < rest.len() && rest[i].starts_with('-') {
                i += if takes.contains(&rest[i].as_str()) {
                    2
                } else {
                    1
                };
            }
            if i + 1 < rest.len() {
                parse_into(&rest[i + 1..].join(" "), depth + 1, out);
            }
        }
        "su" | "runuser" | "script" => {
            for (i, w) in rest.iter().enumerate() {
                if w == "-c" || w == "--command" {
                    if let Some(s) = rest.get(i + 1) {
                        parse_into(s, depth + 1, out);
                    }
                } else if let Some(s) = w.strip_prefix("--command=") {
                    parse_into(s, depth + 1, out);
                }
            }
        }
        "git" => {
            let g = git_call(&c.argv);
            match g.sub.as_deref() {
                Some("rebase") => {
                    for (i, w) in g.args.iter().enumerate() {
                        let v = if w == "-x" || w == "--exec" {
                            g.args.get(i + 1).cloned()
                        } else if let Some(v) = w.strip_prefix("--exec=") {
                            Some(v.to_string())
                        } else if w.starts_with("-x") && w.len() > 2 {
                            Some(w[2..].to_string())
                        } else {
                            None
                        };
                        if let Some(v) = v {
                            parse_into(&v, depth + 1, out);
                        }
                    }
                }
                Some("bisect") if g.args.first().map(String::as_str) == Some("run") => {
                    if depth + 1 > MAX_DEPTH {
                        out.push(marker("<too-deep>"));
                    } else if g.args.len() > 1 {
                        let inner = SimpleCmd {
                            argv: g.args[1..].to_vec(),
                            ..SimpleCmd::default()
                        };
                        expand(inner, depth + 1, out);
                    }
                }
                Some("submodule") => {
                    if let Some(p) = g.args.iter().position(|w| w == "foreach") {
                        let cmd: Vec<&str> = g.args[p + 1..]
                            .iter()
                            .map(String::as_str)
                            .filter(|w| *w != "--recursive")
                            .collect();
                        parse_into(&cmd.join(" "), depth + 1, out);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// A git invocation split into global options, subcommand and the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitCall {
    /// Values of -c and --config-env.
    pub configs: Vec<String>,
    /// Value of -C (last one wins).
    pub dir: Option<String>,
    pub sub: Option<String>,
    pub args: Vec<String>,
}

/// Split a git argv (argv[0] is git) past its global options.
pub fn git_call(argv: &[String]) -> GitCall {
    let mut g = GitCall::default();
    let mut i = 1;
    while i < argv.len() {
        let w = argv[i].as_str();
        let val = argv.get(i + 1).cloned();
        match w {
            "-C" => {
                g.dir = val;
                i += 2;
            }
            "-c" | "--config-env" => {
                if let Some(v) = val {
                    g.configs.push(v);
                }
                i += 2;
            }
            "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" | "--exec-path"
            | "--list-cmds" | "--attr-source" => i += 2,
            _ if w.starts_with("--config-env=") => {
                g.configs.push(w["--config-env=".len()..].to_string());
                i += 1;
            }
            _ if w.starts_with("-c") && w.len() > 2 && !w.starts_with("--") => {
                g.configs.push(w[2..].to_string());
                i += 1;
            }
            _ if w.starts_with('-') => i += 1,
            _ => {
                g.sub = Some(w.to_string());
                g.args = argv[i + 1..].to_vec();
                break;
            }
        }
    }
    g
}

/// Path part of a URL-ish word: query and fragment dropped, trailing slashes trimmed.
fn url_path(w: &str) -> &str {
    let w = w.split(['?', '#']).next().unwrap_or(w);
    w.trim_end_matches('/')
}

fn merge_endpoint(w: &str) -> bool {
    let v = w.split_once('=').map(|(_, v)| v).unwrap_or(w);
    [w, v].iter().any(|x| {
        let p = url_path(x);
        p.ends_with("/merge") || p.ends_with("/auto-merge") || p.ends_with("/automerge")
    })
}

fn merge_mutation(w: &str) -> bool {
    let l = w.to_ascii_lowercase();
    l.contains("mergepullrequest")
        || l.contains("enablepullrequestautomerge")
        || l.contains("mergebranch")
        || l.contains("mergerequestaccept")
        || l.contains("mergerequestsetautomerge")
}

const VCS_CLIS: [&str; 7] = ["gh", "glab", "tea", "fj", "hub", "gitea", "forgejo"];
const HTTP_CLIS: [&str; 8] = [
    "curl", "wget", "http", "https", "xh", "xhs", "httpie", "aria2c",
];

/// Positional words of a VCS CLI call: flags are dropped, and so are the values of the flags
/// that sit between the words of a subcommand (`gh pr -R o/r merge 5` is pr, merge, 5).
fn vcs_positionals<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if matches!(w, "-R" | "--repo" | "--hostname") {
            i += 2;
            continue;
        }
        if !w.starts_with('-') {
            out.push(w);
        }
        i += 1;
    }
    out
}

/// Why a simple command merges a PR or enables auto-merge, if it does.
pub fn merge_problem(c: &SimpleCmd) -> Option<&'static str> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    if VCS_CLIS.contains(&name) {
        let pos = vcs_positionals(&rest);
        if pos
            .windows(2)
            .any(|w| matches!(w[0], "pr" | "mr" | "pulls" | "pull") && w[1] == "merge")
        {
            return Some("a CLI PR merge");
        }
        // A GraphQL body from a file is an ask in host_write_problem.
        if pos.contains(&"api") && rest.iter().any(|w| merge_endpoint(w) || merge_mutation(w)) {
            return Some("an API merge");
        }
    }
    if HTTP_CLIS.contains(&name) && rest.iter().any(|w| merge_endpoint(w) || merge_mutation(w)) {
        return Some("an HTTP merge call");
    }
    None
}

/// A structural guard verdict that is not a plain deny.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Ask(&'static str),
    Deny(&'static str),
}

/// Interpreters whose inline code the guard reads (for VCS calls and runtime-built names).
const ANALYZED: [&str; 6] = ["python", "node", "perl", "ruby", "bun", "deno"];
/// Interpreters the guard does not read: any inline code is an ask.
const OPAQUE: [&str; 21] = [
    "php",
    "lua",
    "luajit",
    "osascript",
    "rscript",
    "r",
    "pwsh",
    "powershell",
    "tclsh",
    "wish",
    "julia",
    "swift",
    "groovy",
    "jshell",
    "kotlin",
    "expect",
    "guile",
    "racket",
    "elixir",
    "erl",
    "scala",
];
const AWKS: [&str; 4] = ["awk", "gawk", "mawk", "nawk"];
const CODE_FLAGS: [&str; 14] = [
    "-c",
    "-e",
    "-E",
    "-p",
    "-pe",
    "-ne",
    "-le",
    "-r",
    "--eval",
    "--print",
    "-Command",
    "-command",
    "-EncodedCommand",
    "-enc",
];

fn rx(cell: &'static std::sync::OnceLock<regex::Regex>, p: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(p).expect("static regex"))
}

fn code_rx() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(
        &R,
        r"(?i)(\bgh\b|\bglab\b|\bhub\b|git.{0,24}(push|send-pack)|/merge|merge-upstream|/merges\b|auto-?merge|graphql)",
    )
}

fn exec_rx() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(
        &R,
        r"(?i)(system|popen|subprocess|child_process|\bexec|spawn|shell_exec|passthru|proc_open|\bos\.|runtime|do shell script|\x60)",
    )
}

/// Signs that code builds a command or name at runtime (concatenation, hex, char codes, base64).
fn obfuscation_rx() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(
        &R,
        r#"(?i)(\\x[0-9a-f]{2}|\\u00[0-9a-f]{2}|chr\(|fromcharcode|fromhex|unhexlify|b64|base64|decode\(|\[::-1\]|reverse|['"]\s*\+\s*['"]|['"]\s*\.\s*['"]|['"]\s*\.\.\s*['"]|join\(|%c|sprintf|\.format\()"#,
    )
}

/// Code the guard cannot read: a shell or at reading stdin, an opaque interpreter running
/// inline code, awk calling system(), alias expansion, su -c or script -c, or analyzed
/// inline code that names a VCS call or builds names at runtime.
pub fn hidden_code_problem(c: &SimpleCmd) -> Option<&'static str> {
    let name = c.name().to_ascii_lowercase();
    let name = name.as_str();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let here = |ops: &[&str]| c.redirects.iter().any(|r| ops.contains(&r.op.as_str()));
    if SHELLS.contains(&name) {
        let has_c = rest
            .iter()
            .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('c'));
        if has_c {
            return None;
        }
        let script = rest.iter().any(|w| !w.starts_with('-'));
        let stdin_flag = rest.iter().any(|w| *w == "-s" || *w == "-");
        if stdin_flag || !script || here(&["<<<", "<<"]) {
            return Some(
                "a shell reads its commands from stdin or a here-string, so they cannot be checked",
            );
        }
        return None;
    }
    match name {
        "at" | "batch"
            if !rest
                .iter()
                .any(|w| matches!(*w, "-l" | "-r" | "-d" | "-c" | "-q")) =>
        {
            return Some("at runs commands read from stdin later, so they cannot be checked")
        }
        "crontab" if !rest.contains(&"-l") => {
            return Some("crontab installs commands that run later, so they cannot be checked")
        }
        "shopt" if rest.contains(&"expand_aliases") => {
            return Some("alias expansion hides what a command name runs")
        }
        "su" | "runuser" | "script"
            if rest
                .iter()
                .any(|w| *w == "-c" || w.starts_with("--command")) =>
        {
            return Some("su -c and script -c run a command string through another shell")
        }
        _ => {}
    }
    let code_after_flag = || -> Option<String> {
        rest.iter()
            .position(|w| CODE_FLAGS.contains(w))
            .map(|p| rest[p + 1..].join(" "))
    };
    if OPAQUE.contains(&name) || name.starts_with("php") || name.starts_with("lua") {
        if code_after_flag().is_some() || here(&["<<<"]) {
            return Some("an interpreter the guard does not read runs inline code");
        }
        return None;
    }
    if AWKS.contains(&name) {
        let prog = rest
            .iter()
            .find(|w| !w.starts_with('-'))
            .copied()
            .unwrap_or("");
        let l = prog.to_ascii_lowercase();
        if l.contains("system") || l.contains("getline") || awk_pipe(prog) {
            return Some("awk runs a command (system, getline or a pipe), so it cannot be checked");
        }
        return None;
    }
    if ANALYZED.iter().any(|i| name.starts_with(i)) {
        let mut text = code_after_flag().unwrap_or_default();
        for r in c.redirects.iter().filter(|r| r.op == "<<<") {
            text.push(' ');
            text.push_str(&r.target);
        }
        if code_rx().is_match(&text) {
            return Some(
                "inline code mentions a VCS CLI, a push or a merge, so it cannot be checked",
            );
        }
        if exec_rx().is_match(&text) && obfuscation_rx().is_match(&text) {
            return Some("inline code runs a command whose name is built at runtime, so it cannot be checked");
        }
    }
    None
}

fn awk_pipe(prog: &str) -> bool {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(&R, r#"(print|printf)[^|]*\|\s*""#).is_match(prog)
}

/// gh alias set or import, and gh extension, add commands the guard cannot see.
pub fn vcs_meta_problem(c: &SimpleCmd) -> Option<&'static str> {
    if c.name() != "gh" {
        return None;
    }
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let pos = vcs_positionals(&rest);
    match (pos.first().copied(), pos.get(1).copied()) {
        (Some("alias"), Some("set" | "import")) => {
            Some("gh alias set or import defines commands the guard cannot see. Ask the owner.")
        }
        (Some("extension" | "extensions" | "ext"), sub)
            if !matches!(sub, Some("list" | "ls" | "search" | "browse")) =>
        {
            Some("gh extensions run code the guard cannot see. Ask the owner.")
        }
        _ => None,
    }
}

fn is_branch_flag(w: &str) -> bool {
    matches!(w, "--base" | "-B" | "--target-branch" | "-b")
}

fn base_value(v: &str) -> Option<Check> {
    if v.contains('$') {
        return Some(Check::Ask(
            "the PR base is a variable, so the guard cannot see it. Pass --base staging.",
        ));
    }
    let mut v = v
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_ascii_lowercase();
    for p in ["refs/heads/", "remotes/", "origin/"] {
        if let Some(s) = v.strip_prefix(p) {
            v = s.to_string();
        }
    }
    (v == "main" || v == "master").then_some(Check::Deny("PRs target staging, never main."))
}

/// A PR create or edit whose base is main or master, is not a plain branch name, is a variable,
/// or (on create) is missing. Covers gh, glab (create, update), tea and hub pull-request.
pub fn base_problem(c: &SimpleCmd) -> Option<Check> {
    let name = c.name();
    if !VCS_CLIS.contains(&name) {
        return None;
    }
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let pos = vcs_positionals(&rest);
    let hub_pr = name == "hub" && pos.first() == Some(&"pull-request");
    let create = hub_pr
        || pos
            .windows(2)
            .any(|w| matches!(w[0], "pr" | "mr" | "pulls") && w[1] == "create");
    let edit = pos
        .windows(2)
        .any(|w| matches!(w[0], "pr" | "mr" | "pulls") && matches!(w[1], "edit" | "update"));
    if !create && !edit {
        return None;
    }
    let strict_b = hub_pr || name == "glab";
    let mut saw_base = false;
    for (i, w) in rest.iter().enumerate() {
        // (value, strict): strict flags are always the base, so a leading '-' is refused.
        let found: Option<(&str, bool)> = if is_branch_flag(w) {
            Some((
                rest.get(i + 1).copied().unwrap_or(""),
                *w != "-b" || strict_b,
            ))
        } else if let Some(v) = w
            .strip_prefix("--base=")
            .or_else(|| w.strip_prefix("--target-branch="))
        {
            Some((v, true))
        } else if w.len() > 2
            && !w.starts_with("--")
            && (w.starts_with("-B") || w.starts_with("-b"))
        {
            Some((&w[2..], w.starts_with("-B") || strict_b))
        } else {
            None
        };
        let Some((val, strict)) = found else { continue };
        if strict {
            saw_base = true;
        }
        let tv = val.trim().trim_matches(|c| c == '"' || c == '\'');
        if strict && (tv.is_empty() || tv.starts_with('-')) {
            return Some(Check::Deny(
                "the PR base value is not a plain branch name. Pass --base staging.",
            ));
        }
        if let Some(chk) = base_value(val) {
            if strict || matches!(chk, Check::Deny(_)) {
                return Some(chk);
            }
        }
    }
    if create && !saw_base {
        return Some(Check::Ask(
            "a PR without --base goes to the repo default branch. Pass --base staging.",
        ));
    }
    None
}

fn git_host(w: &str) -> bool {
    // API path shapes shared by the common git hosts; no host names in code.
    let l = w.to_ascii_lowercase();
    [
        "/repos/",
        "/orgs/",
        "/user/",
        "/api/v1/",
        "/api/v3",
        "/api/v4",
        "/graphql",
        "/projects/",
        "/rest/api/",
    ]
    .iter()
    .any(|p| l.contains(p))
        || l.starts_with("repos/")
        || l.starts_with("graphql")
}

/// API path of a URL or endpoint word: host and api/v3 or api/v4 prefixes dropped.
fn api_path(w: &str) -> String {
    let mut p = w.split(['?', '#']).next().unwrap_or(w).to_string();
    if let Some(i) = p.find("://") {
        p = p[i + 3..]
            .split_once('/')
            .map(|(_, r)| r)
            .unwrap_or("")
            .to_string();
    }
    let mut p = p.trim_matches('/').to_ascii_lowercase();
    for pre in ["api/v3/", "api/v4/", "api/"] {
        if let Some(s) = p.strip_prefix(pre) {
            p = s.to_string();
        }
    }
    p
}

const DENY_MUTATIONS: [&str; 12] = [
    "createcommitonbranch",
    "updateref",
    "createref",
    "deleteref",
    "mergebranch",
    "mergepullrequest",
    "enablepullrequestautomerge",
    "updatepullrequestbranch",
    "createbranchprotectionrule",
    "updatebranchprotectionrule",
    "deletebranchprotectionrule",
    "updaterepository",
];
const ALLOW_MUTATIONS: [&str; 6] = [
    "addcomment",
    "createissue",
    "createpullrequest",
    "addpullrequestreview",
    "addpullrequestreviewcomment",
    "addreaction",
];

fn graphql_check(body: &str) -> Option<Check> {
    let l = body.to_ascii_lowercase();
    if DENY_MUTATIONS.iter().any(|m| l.contains(m)) {
        return Some(Check::Deny(
            "this GraphQL mutation can move a branch or merge. Only the owner does this.",
        ));
    }
    let at = l.find("mutation")?;
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let names = rx(&R, r"([a-z_][a-z0-9_]*)\s*\(");
    let tail = &l[at + "mutation".len()..];
    let op_name = tail
        .trim_start()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    let unknown = names
        .captures_iter(tail)
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
        .filter(|n| *n != op_name && *n != "mutation")
        .any(|n| !ALLOW_MUTATIONS.contains(&n));
    let any_allowed = ALLOW_MUTATIONS.iter().any(|m| tail.contains(m));
    (unknown || !any_allowed).then_some(Check::Deny(
        "GraphQL mutations are owner-only except comments, issues, reviews and creating a PR.",
    ))
}

fn field_base(fields: &[String], keys: &[&str]) -> Option<Check> {
    for f in fields {
        for k in keys {
            for key in [
                format!("{k}="),
                format!("\"{k}\":\""),
                format!("\"{k}\": \""),
            ] {
                if let Some(i) = f.find(&key) {
                    let v = f[i + key.len()..]
                        .split(['"', '&', ' ', ','])
                        .next()
                        .unwrap_or("");
                    if let Some(c) = base_value(v) {
                        return Some(c);
                    }
                }
            }
        }
    }
    None
}

/// REST writes the guard allows: open a PR, open an issue, comment, review. A PR base of main
/// or master is denied; a variable base is an ask.
fn rest_allowed(path: &str, method: &str, fields: &[String]) -> Option<Check> {
    let s: Vec<&str> = path.split('/').collect();
    let num = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    let deny = Some(Check::Deny(
        "writes to the git host API are owner-only, except opening a PR or an issue and commenting.",
    ));
    if method != "POST" {
        return deny;
    }
    match s.as_slice() {
        ["repos", _, _, "pulls"] => field_base(fields, &["base"]),
        ["projects", _, "merge_requests"] => field_base(fields, &["target_branch"]),
        ["repos", _, _, "issues"] | ["projects", _, "issues"] => None,
        ["repos", _, _, "issues" | "pulls", n, "comments" | "reviews"] if num(n) => None,
        ["projects", _, "issues" | "merge_requests", n, "notes"] if num(n) => None,
        _ => deny,
    }
}

/// Default-deny for writes to a git host API through a VCS CLI api call or an HTTP client.
/// A write is a POST, PUT, PATCH or DELETE method, or body fields. Allowed: open a PR (base not
/// main), open an issue, comment, review, and the matching GraphQL mutations. An unknown
/// target, method or GraphQL body is an ask.
pub fn host_write_problem(c: &SimpleCmd) -> Option<Check> {
    let name = c.name();
    let vcs = VCS_CLIS.contains(&name);
    let http = HTTP_CLIS.contains(&name);
    if !vcs && !http {
        return None;
    }
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let mut method: Option<String> = None;
    let mut fields: Vec<String> = Vec::new();
    let mut from_file = false;
    let mut target: Option<&str> = None;
    let mut is_api = !vcs;
    let value_flags: &[&str] = if vcs {
        &[
            "-H",
            "--header",
            "-q",
            "--jq",
            "-t",
            "--template",
            "--hostname",
            "--cache",
            "-p",
            "--preview",
            "-R",
            "--repo",
        ]
    } else {
        &[
            "-H",
            "--header",
            "-o",
            "--output",
            "-u",
            "--user",
            "-A",
            "--user-agent",
            "-e",
            "--referer",
            "-b",
            "--cookie",
            "-c",
            "--cookie-jar",
            "-m",
            "--max-time",
            "-w",
            "--write-out",
            "-x",
            "--proxy",
            "--connect-timeout",
            "-K",
            "--config",
        ]
    };
    let field_flags: &[&str] = if vcs {
        &["-f", "-F", "--field", "--raw-field"]
    } else {
        &[
            "-d",
            "--data",
            "--data-raw",
            "--data-binary",
            "--data-urlencode",
            "--data-ascii",
            "--json",
            "-F",
            "--form",
            "--form-string",
            "--post-data",
            "--body-data",
        ]
    };
    let file_flags: &[&str] = &[
        "--input",
        "-T",
        "--upload-file",
        "--post-file",
        "--body-file",
    ];
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        let l = w.to_ascii_lowercase();
        let next = rest.get(i + 1).copied();
        if vcs && !is_api {
            if w == "api" {
                is_api = true;
            } else if matches!(w, "-R" | "--repo" | "--hostname") {
                i += 1;
            }
            i += 1;
            continue;
        }
        if w == "-X" || l == "--method" || l == "--request" {
            method = next.map(str::to_ascii_uppercase);
            i += 2;
            continue;
        }
        if let Some(v) = l
            .strip_prefix("--method=")
            .or_else(|| l.strip_prefix("--request="))
        {
            method = Some(v.to_ascii_uppercase());
            i += 1;
            continue;
        }
        if w.starts_with("-X") && w.len() > 2 {
            method = Some(w[2..].to_ascii_uppercase());
            i += 1;
            continue;
        }
        let mut push_field = |v: &str| {
            if v.starts_with('@') || v.contains("=@") {
                from_file = true;
            }
            fields.push(v.to_string());
        };
        if field_flags.contains(&w) {
            if let Some(v) = next {
                push_field(v);
            }
            i += 2;
            continue;
        }
        if file_flags.contains(&w) {
            from_file = true;
            i += 2;
            continue;
        }
        if let Some((k, v)) = w.split_once('=') {
            if field_flags.contains(&k) {
                push_field(v);
                i += 1;
                continue;
            }
            if file_flags.contains(&k) {
                from_file = true;
                i += 1;
                continue;
            }
            if k == "--url" {
                target = Some(&w[k.len() + 1..]);
                i += 1;
                continue;
            }
        }
        if w.starts_with('-')
            && !w.starts_with("--")
            && w.len() > 2
            && field_flags.contains(&&w[..2])
        {
            push_field(&w[2..]);
            i += 1;
            continue;
        }
        if value_flags.contains(&w) || w == "--url" {
            if w == "--url" {
                target = next;
            }
            i += 2;
            continue;
        }
        if !w.starts_with('-') && target.is_none() && (vcs || w.contains("://") || git_host(w)) {
            target = Some(w);
        }
        i += 1;
    }
    if !is_api {
        return None;
    }
    let write = match method.as_deref() {
        Some(m) if m.contains('$') => {
            return Some(Check::Ask(
                "the HTTP method is a variable, so the guard cannot see the write",
            ))
        }
        Some("GET" | "HEAD" | "OPTIONS") => false,
        Some(_) => true,
        None => !fields.is_empty() || from_file,
    };
    if !write {
        return None;
    }
    let target = match target {
        Some(t) if !t.contains('$') => t,
        _ if vcs => {
            return Some(Check::Ask(
                "the API endpoint is a variable or missing, so the guard cannot see the write",
            ))
        }
        _ => {
            return Some(Check::Ask(
                "an HTTP write to a target the guard cannot see (a variable or no URL)",
            ))
        }
    };
    if http && !git_host(target) {
        return None;
    }
    let path = api_path(target);
    let m = method.unwrap_or_else(|| "POST".into());
    if path == "graphql" || path.ends_with("/graphql") {
        let query_var = fields.iter().any(|f| {
            let v = f.strip_prefix("query=").unwrap_or(f);
            v.starts_with('$') || v.contains("$SUBST")
        });
        if from_file || query_var {
            return Some(Check::Ask(
                "the GraphQL query comes from a file or a variable, so it cannot be checked",
            ));
        }
        return graphql_check(&fields.join(" "));
    }
    rest_allowed(&path, &m, &fields)
}

const PROTECTED_BRANCHES: [&str; 3] = ["main", "master", "staging"];

fn protected_branch(r: &str) -> bool {
    let r = r.trim_start_matches("refs/heads/");
    let r = r.strip_prefix("refs/remotes/origin/").unwrap_or(r);
    PROTECTED_BRANCHES.contains(&r.to_ascii_lowercase().as_str())
}

fn tag_like(r: &str) -> bool {
    let b = r.as_bytes();
    let digits = if b.first() == Some(&b'v') || b.first() == Some(&b'V') {
        &r[1..]
    } else {
        r
    };
    !digits.is_empty()
        && digits.chars().next().is_some_and(|c| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c.is_ascii_alphanumeric())
        && !r.contains('/')
}

/// What the guard knows about the local repo when it checks a push.
pub trait RepoFacts {
    fn current_branch(&self) -> Option<String>;
    fn is_tag(&self, name: &str) -> bool;
}

/// No repo facts (no repo root).
pub struct NoFacts;
impl RepoFacts for NoFacts {
    fn current_branch(&self) -> Option<String> {
        None
    }
    fn is_tag(&self, _: &str) -> bool {
        false
    }
}

/// Why a git push is owner-only, if it is.
pub fn push_problem(args: &[String], facts: &dyn RepoFacts) -> Option<&'static str> {
    let mut delete = false;
    let mut pos: Vec<String> = Vec::new();
    let mut extra_refs: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let w = args[i].as_str();
        if w == "--" {
            pos.extend(args[i + 1..].iter().cloned());
            break;
        }
        if let Some(long) = w.strip_prefix("--") {
            let (k, v) = match long.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (long, None),
            };
            match k {
                "mirror" | "all" | "branches" | "tags" | "follow-tags" | "prune" => {
                    return Some("pushes every branch or tag at once. Push only your kojo/ branch.")
                }
                "force" => {
                    return Some(
                        "no plain force push. Use --force-with-lease on your own kojo/ branch.",
                    )
                }
                "receive-pack" | "exec" => {
                    return Some("a custom receive-pack runs remote code. Ask the owner.")
                }
                "delete" => {
                    delete = true;
                    if let Some(v) = v {
                        extra_refs.push(format!(":{v}"));
                    }
                }
                "force-with-lease" => {
                    if let Some(v) = v {
                        let r = v.split(':').next().unwrap_or(v);
                        if protected_branch(r) || r.starts_with("refs/tags/") {
                            return Some("never push to main or staging.");
                        }
                    }
                }
                "repo" | "push-option" if v.is_none() => i += 1,
                _ => {}
            }
            i += 1;
            continue;
        }
        if w.starts_with('-') && w.len() > 1 {
            if w == "-o" {
                i += 2;
                continue;
            }
            for ch in w[1..].chars() {
                match ch {
                    'f' => {
                        return Some(
                            "no plain force push. Use --force-with-lease on your own kojo/ branch.",
                        )
                    }
                    'd' => delete = true,
                    _ => {}
                }
            }
            i += 1;
            continue;
        }
        pos.push(w.to_string());
        i += 1;
    }
    let mut refspecs: Vec<String> = pos.iter().skip(1).cloned().collect();
    if delete {
        refspecs = refspecs
            .into_iter()
            .map(|r| format!(":{}", r.trim_start_matches(':')))
            .collect();
    }
    refspecs.extend(extra_refs);
    if refspecs.is_empty() {
        if let Some(b) = facts.current_branch() {
            if protected_branch(&b) {
                return Some("never push to main or staging. Push your kojo/<KEY>-<id>-<slug> branch and open a PR to staging.");
            }
        }
        return None;
    }
    for r in &refspecs {
        if r.contains('*') {
            return Some(
                "a wildcard refspec can push main or staging. Name your own kojo/ branch.",
            );
        }
        if r.starts_with('+') {
            return Some(
                "no plain force push (+refspec). Use --force-with-lease on your own kojo/ branch.",
            );
        }
        let (src, dst) = match r.split_once(':') {
            Some((s, d)) => (s, d),
            None => (r.as_str(), r.as_str()),
        };
        if src.is_empty() && protected_branch(dst) {
            return Some("never delete main or staging.");
        }
        let src_is_head = src == "HEAD" || src == "@";
        let dst = if dst == "HEAD" || dst == "@" {
            match facts.current_branch() {
                Some(b) => b,
                None => dst.to_string(),
            }
        } else {
            dst.to_string()
        };
        if protected_branch(&dst) {
            return Some("never push to main or staging. Push your kojo/<KEY>-<id>-<slug> branch and open a PR to staging.");
        }
        if !r.contains(':') && src_is_head {
            if let Some(b) = facts.current_branch() {
                if protected_branch(&b) {
                    return Some("never push to main or staging. Push your kojo/<KEY>-<id>-<slug> branch and open a PR to staging.");
                }
            }
        }
        if dst.starts_with("refs/tags/")
            || src.starts_with("refs/tags/")
            || (!src.is_empty() && (tag_like(src) || facts.is_tag(src)))
            || tag_like(&dst)
        {
            return Some("only the owner tags and releases.");
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        parse(s).iter().map(|c| c.line()).collect()
    }

    #[test]
    fn splits_quotes_and_operators() {
        let v = parse(r#"echo 'a b' "c $HOME" && /usr/bin/gh pr merge 1 | cat; ls"#);
        assert_eq!(v[0].argv, vec!["echo", "a b", "c $HOME"]);
        assert_eq!(v[1].line(), "gh pr merge 1");
        assert_eq!(v[2].line(), "cat");
        assert_eq!(v[3].line(), "ls");
    }

    #[test]
    fn follows_nested_commands() {
        let all = names(
            r#"bash -lc "eval 'gh pr merge 2'"; echo $(git push origin main) `x`; (cd a && rm b)"#,
        );
        assert!(all.iter().any(|l| l == "gh pr merge 2"), "{all:?}");
        assert!(all.iter().any(|l| l == "git push origin main"), "{all:?}");
        assert!(all.iter().any(|l| l == "x"), "{all:?}");
        assert!(all.iter().any(|l| l == "rm b"), "{all:?}");
    }

    #[test]
    fn unwraps_wrappers_and_redirects() {
        let v = parse("sudo -u root env A=1 timeout 5 'gh' pr merge 3 > out.txt 2>&1");
        let last = v.last().unwrap();
        assert_eq!(last.line(), "gh pr merge 3");
        assert!(last
            .redirects
            .iter()
            .any(|r| r.writes() && r.target == "out.txt"));
        let a = parse("GIT_CONFIG_COUNT=1 git status");
        assert_eq!(a[0].assigns, vec!["GIT_CONFIG_COUNT=1"]);
    }

    #[test]
    fn depth_is_capped() {
        let s = format!("{}gh pr merge 1", "eval ".repeat(40));
        assert!(parse(&s).iter().any(|c| c.line() == "<too-deep>"));
    }

    #[test]
    fn git_globals_are_skipped() {
        let argv: Vec<String> = [
            "git",
            "-C",
            "x",
            "-c",
            "core.hooksPath=h",
            "push",
            "origin",
            "main",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let g = git_call(&argv);
        assert_eq!(g.sub.as_deref(), Some("push"));
        assert_eq!(g.configs, vec!["core.hooksPath=h"]);
        assert!(push_problem(&g.args, &NoFacts).is_some());
    }
}
