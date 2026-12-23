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
    /// xargs or find adds words the text does not show, up to a whole command.
    pub fed: bool,
    /// env -i or exec -c: what it runs starts without HOME.
    pub new_env: bool,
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

/// A basename that runs the kojo binary: any letter case (case-insensitive filesystems), with or
/// without .exe.
pub fn is_kojo(name: &str) -> bool {
    name.eq_ignore_ascii_case("kojo") || name.eq_ignore_ascii_case("kojo.exe")
}

/// The tool a command word runs, in any letter case and with or without .exe.
pub fn tool(w: &str) -> String {
    let name = basename(w).to_ascii_lowercase();
    name.trim_end_matches(".exe").to_string()
}

/// A word the shell builds at run time: a variable, a substitution, a glob or a brace list. It
/// can become any word, or several.
pub fn is_computed(w: &str) -> bool {
    w.contains(['$', '`', '*', '?', '[', '{'])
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
                // ANSI-C quoting. Only \\ and \' are read; any other escape (\x67, \147, \u0067, \n)
                // makes bash build a different word than the text shows, so the word is
                // computed and the guard asks.
                b.in_word = true;
                i += 2;
                let mut body = String::new();
                let mut computed = false;
                while i < chars.len() && chars[i] != '\'' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        let e = chars[i + 1];
                        if e == '\\' || e == '\'' {
                            body.push(e);
                        } else {
                            computed = true;
                        }
                        i += 2;
                        continue;
                    }
                    body.push(chars[i]);
                    i += 1;
                }
                if computed {
                    b.word.push_str("$SUBST");
                } else {
                    b.word.push_str(&body);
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
                let mut fd = String::new();
                if b.in_word && !b.word.is_empty() && b.word.chars().all(|d| d.is_ascii_digit()) {
                    fd = std::mem::take(&mut b.word);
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
                // An input redirect on another fd (exec 3< f) only opens a file; keep its fd
                // so it is not read as the shell's own stdin.
                let keep_fd = c == '<' && !fd.trim_start_matches('0').is_empty();
                b.pending = Some(if keep_fd {
                    format!("{fd}{op}")
                } else {
                    op.to_string()
                });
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

const RESERVED: [&str; 15] = [
    "!", "{", "}", "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "time",
    "builtin", "coproc",
];
// busybox is a transparent wrapper (wrapper_skip): busybox sed / busybox sh -c run as the applet.
const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "fish"];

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
    if is_kojo(name) {
        // kojo sandbox exec|start <flags> -- <command>: the command after -- is what runs.
        // A computed subcommand or verb can be exec or start, so it is unwrapped too.
        let is = |w: &String, names: &[&str]| is_computed(w) || names.contains(&w.as_str());
        let end = rest.iter().position(|w| w == "--")?;
        let runs = match &rest[..end] {
            [s] => is_computed(s),
            [s, v, ..] => is(s, &["sandbox"]) && (is_computed(s) || is(v, &["exec", "start"])),
            [] => false,
        };
        return runs.then_some(end + 1);
    }
    let takes_value: &[&str] = match name {
        "sudo" | "doas" => &["-u", "-g", "-C", "-h", "-p", "-U", "-r", "-t", "-D", "-R"],
        "env" => &["-u", "-C", "-P", "-a", "--unset", "--chdir", "--argv0"],
        "pkexec" => &["--user"],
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
            "-J",
            "-R",
            "-S",
            "--arg-file",
            "--delimiter",
            "--max-args",
            "--max-chars",
            "--max-procs",
            "--process-slot-var",
        ],
        "stdbuf" => &["-i", "-o", "-e"],
        "ionice" => &["-c", "-n", "-p"],
        // exec [-cl] [-a NAME] command: -a takes a name; the command is what runs.
        "exec" => &["-a"],
        "command" | "nohup" | "setsid" | "unbuffer" | "caffeinate" | "watch" | "chronic"
        | "busybox" => &[],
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
        if !w.starts_with('-') || (w == "-" && name != "env") {
            break;
        }
        // xargs -0I {} is -0 -I {}: the first letter that takes a value ends the bundle.
        let bundle = || {
            let glued = |l| name == "xargs" && matches!(l, 'i' | 'e' | 'l');
            let value = |l| takes_value.contains(&format!("-{l}").as_str());
            let at = w[1..].find(|l| glued(l) || value(l));
            at.is_some_and(|at| at + 2 == w.len()) && !w.ends_with(glued)
        };
        if takes_value.contains(&w.as_str()) || (!w.starts_with("--") && bundle()) {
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

/// A flag word of one dash with this letter in it.
fn short(w: &str, letter: char) -> bool {
    w.starts_with('-') && !w.starts_with("--") && w.contains(letter)
}

fn expand(mut c: SimpleCmd, depth: usize, out: &mut Vec<SimpleCmd>) {
    // Everything pushed from here on gets words at run time.
    let mut fed_from = c.fed.then_some(out.len());
    loop {
        while c.argv.first().is_some_and(|w| is_assign(w)) {
            let w = c.argv.remove(0);
            c.assigns.push(w);
        }
        let Some(first) = c.argv.first().cloned() else {
            break;
        };
        let name = tool(&first);
        if RESERVED.contains(&name.as_str()) {
            c.argv.remove(0);
            continue;
        }
        if name == "env" {
            for (pos, w) in c.argv.iter().enumerate() {
                let s = if w == "--split-string" {
                    c.argv.get(pos + 1).cloned()
                } else if let Some(v) = w.strip_prefix("--split-string=") {
                    Some(v.to_string())
                } else if let Some((_, v)) = w.split_once('S').filter(|_| short(w, 'S')) {
                    // -iS 'words' too: a bundle that ends in S.
                    let next = || c.argv.get(pos + 1).cloned();
                    Some(v.to_string()).filter(|v| !v.is_empty()).or_else(next)
                } else {
                    None
                };
                if let Some(s) = s {
                    // The string can start with env's own flags.
                    parse_into(&format!("env {s}"), depth + 1, out);
                }
            }
        }
        if name == "xargs" {
            fed_from.get_or_insert(out.len());
        }
        if let Some(n) = wrapper_skip(&name, &c.argv[1..]) {
            let new_env = c.argv[1..].iter().take(n).any(|w| match name.as_str() {
                "env" => w == "-" || w.starts_with("--i") || short(w, 'i'),
                "exec" => short(w, 'c'),
                _ => false,
            });
            if name == "env" {
                // env NAME=value cmd: the assignments belong to cmd.
                let moved: Vec<String> = c.argv[1..=n.min(c.argv.len() - 1)]
                    .iter()
                    .filter(|w| is_assign(w))
                    .cloned()
                    .collect();
                c.assigns.extend(moved);
            }
            let mut stub = vec![first.clone()];
            if is_kojo(&name) {
                // The guard checks kojo's own words (--root, --run) on the stub.
                stub.extend_from_slice(&c.argv[1..=n.min(c.argv.len() - 1)]);
            }
            if name == "env" {
                // Round 29 (N109): env -C <dir> is kept on the stub, so a check can follow it.
                let words = &c.argv[1..=n.min(c.argv.len() - 1)];
                let dir = words.iter().enumerate().find_map(|(i, w)| {
                    if w == "-C" || w == "--chdir" {
                        words.get(i + 1).cloned()
                    } else {
                        w.strip_prefix("--chdir=").map(str::to_string)
                    }
                });
                if let Some(d) = dir {
                    stub.extend(["-C".to_string(), d]);
                }
            }
            out.push(SimpleCmd {
                assigns: c.assigns.clone(),
                argv: stub,
                new_env,
                ..SimpleCmd::default()
            });
            c.argv.drain(..=n.min(c.argv.len() - 1));
            continue;
        }
        break;
    }
    let name = tool(c.name());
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
    for inner in fed_from.map_or(&mut [][..], |from| &mut out[from..]) {
        inner.fed = true;
    }
}

/// The -c command strings of su, runuser or script. A short-flag bundle with c in it (-qc,
/// -lc) is -c: the command is the rest of the bundle after c, or the next word.
pub fn command_strings(rest: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i].as_str();
        if w == "--command" || w == "-c" {
            if let Some(s) = rest.get(i + 1) {
                out.push(s.clone());
            }
            i += 2;
            continue;
        }
        if let Some(s) = w.strip_prefix("--command=") {
            out.push(s.to_string());
        } else if w.len() > 1 && w.starts_with('-') && !w.starts_with("--") {
            // The flag letters come first (-qc); a command glued on (-cgh\ pr\ merge) is the tail.
            if let Some(p) = w
                .find('c')
                .filter(|p| w[1..*p].chars().all(|c| c.is_ascii_alphabetic()))
            {
                let tail = &w[p + 1..];
                if tail.is_empty() {
                    if let Some(s) = rest.get(i + 1) {
                        out.push(s.clone());
                    }
                    i += 2;
                    continue;
                }
                out.push(tail.to_string());
            }
        }
        i += 1;
    }
    out
}

/// Unquoted brace expansion ({a,b} or {1..3}) anywhere in a command line. The guard does not
/// expand braces, so a line that has them cannot be read word by word.
pub fn has_brace_expansion(cmd: &str) -> bool {
    let b: Vec<char> = cmd.chars().collect();
    let (mut sq, mut dq) = (false, false);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if sq {
            if c == '\'' {
                sq = false;
            }
        } else if c == '\\' {
            i += 1;
        } else if dq {
            if c == '"' {
                dq = false;
            }
        } else if c == '\'' {
            sq = true;
        } else if c == '"' {
            dq = true;
        } else if c == '{' && (i == 0 || b[i - 1] != '$') {
            let mut depth = 1;
            let mut j = i + 1;
            let mut found = false;
            while j < b.len() {
                let x = b[j];
                if x.is_whitespace() || matches!(x, ';' | '|' | '&' | '(' | ')') {
                    break;
                }
                if x == '{' {
                    depth += 1;
                } else if x == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                } else if x == ',' || (x == '.' && b.get(j + 1) == Some(&'.')) {
                    found = true;
                }
                j += 1;
            }
            if found && depth == 0 {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Commands that another command runs: ssh's remote command, su/script -c, git rebase -x and
/// --exec, git bisect run and git submodule foreach. Each is checked like a top-level command.
fn nested_commands(c: &SimpleCmd, depth: usize, out: &mut Vec<SimpleCmd>) {
    let rest: &[String] = c.argv.get(1..).unwrap_or(&[]);
    match tool(c.name()).as_str() {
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
        "find" => {
            // find ... -exec CMD ... ; (or +): each CMD is checked like a top-level command.
            let mut i = 0;
            while i < rest.len() {
                if matches!(rest[i].as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                    let words: Vec<String> = rest[i + 1..]
                        .iter()
                        .take_while(|w| !matches!(w.as_str(), ";" | "+" | "\\;"))
                        .cloned()
                        .collect();
                    i += words.len() + 1;
                    if depth + 1 > MAX_DEPTH {
                        out.push(marker("<too-deep>"));
                    } else if !words.is_empty() {
                        let inner = SimpleCmd {
                            // {} is the command itself, or the one kojo sandbox runs after --.
                            fed: words[0].contains("{}")
                                || words
                                    .iter()
                                    .skip_while(|w| *w != "--")
                                    .any(|w| w.contains("{}")),
                            argv: words,
                            ..SimpleCmd::default()
                        };
                        expand(inner, depth + 1, out);
                    }
                }
                i += 1;
            }
        }
        "su" | "runuser" | "script" => {
            for s in command_strings(rest) {
                parse_into(&s, depth + 1, out);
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

/// True for a git host CLI (its own api and subcommand checks apply).
pub(crate) fn is_vcs_cli(name: &str) -> bool {
    VCS_CLIS.contains(&name)
}
const HTTP_CLIS: [&str; 8] = [
    "curl", "wget", "http", "https", "xh", "xhs", "httpie", "aria2c",
];

/// The leading words of a VCS CLI call, and whether a flag sits where a word of the subcommand
/// should be. Only -R, --repo and --hostname (with a value) and the help flags may sit before the
/// group or between the group and the verb; any other flag there could carry a value that looks
/// like the verb (`gh pr --body view merge 5`), so the call is an ask.
struct VcsLead<'a> {
    /// The group and the verb: at most two words, taken only from the leading positions.
    pos: Vec<&'a str>,
    flag_before_group: bool,
    flag_before_verb: bool,
}

fn vcs_lead<'a>(rest: &[&'a str]) -> VcsLead<'a> {
    let mut lead = VcsLead {
        pos: Vec::new(),
        flag_before_group: false,
        flag_before_verb: false,
    };
    let mut i = 0;
    while i < rest.len() && lead.pos.len() < 2 {
        let w = rest[i];
        if matches!(w, "-R" | "--repo" | "--hostname") {
            i += 2;
            continue;
        }
        if w.starts_with("--repo=")
            || w.starts_with("--hostname=")
            || (w.starts_with("-R") && !w.starts_with("--"))
            || matches!(w, "-h" | "--help" | "--version")
        {
            i += 1;
            continue;
        }
        if w.starts_with('-') {
            if lead.pos.is_empty() {
                lead.flag_before_group = true;
            } else {
                lead.flag_before_verb = true;
            }
        } else {
            lead.pos.push(w);
        }
        i += 1;
    }
    lead
}

/// Why a simple command merges a PR or enables auto-merge, if it does.
pub fn merge_problem(c: &SimpleCmd) -> Option<&'static str> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    if VCS_CLIS.contains(&name) {
        // The group and verb are the leading words. A flag before the verb is an ask in
        // vcs_cli_problem, so a word merge after the verb is just an argument.
        let lead = vcs_lead(&rest);
        if lead.pos.len() == 2
            && matches!(lead.pos[0], "pr" | "mr" | "pulls" | "pull")
            && matches!(lead.pos[1], "merge" | "accept" | "m")
        {
            return Some("a CLI PR merge");
        }
        // A GraphQL body from a file is an ask in host_write_problem.
        if rest.contains(&"api") && rest.iter().any(|w| merge_endpoint(w) || merge_mutation(w)) {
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

/// What follows the code flag in `w`, when `w` is one: -c, -e, -E and the rest of CODE_FLAGS, any
/// short bundle with c, e or E in it (-Bc, -we, -Ic), and --eval= or --print=. A command glued
/// on to the flag (-e'code') comes back as the tail; otherwise the tail is empty.
fn code_flag_tail(w: &str) -> Option<&str> {
    if CODE_FLAGS.contains(&w) {
        return Some("");
    }
    if let Some(t) = w
        .strip_prefix("--eval=")
        .or_else(|| w.strip_prefix("--print="))
    {
        return Some(t);
    }
    if w.len() > 1 && w.starts_with('-') && !w.starts_with("--") {
        let b = &w[1..];
        let p = b.find(['c', 'e', 'E'])?;
        if b[..p].chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(&b[p + 1..]);
        }
    }
    None
}

fn rx(cell: &'static std::sync::OnceLock<regex::Regex>, p: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(p).expect("static regex"))
}

fn code_rx() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(
        &R,
        r"(?i)(\bgh\b|\bglab\b|\bhub\b|git.{0,24}(push|send-pack)|/merge|merge-upstream|/merges\b|auto-?merge|graphql|/repos/|api/v[34]|curlrc|wgetrc|curl_home)",
    )
}

fn exec_rx() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(
        &R,
        r"(?i)(system|popen|subprocess|child_process|\bexec|spawn|shell_exec|passthru|proc_open|\bos\.(popen|exec|spawn|posix_spawn|fork)|runtime|do shell script|\x60)",
    )
}

/// Dynamic-call primitives of the analyzed interpreters. Inline code that uses one can name any
/// function at runtime, so the checks above cannot see what it calls.
fn dynamic_rx() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    rx(
        &R,
        r#"(?i)(__\w+__|\bgetattr\b|\bsetattr\b|importlib|\bglobals\b|\blocals\b|\bbuiltins\b|\bcompile\b|\bbreakpoint\b|ctypes|\beval\b|(?-i:\bFunction\s*\()|\bsend\b|public_send|const_get|constantize|instance_eval|class_eval|module_eval|\bkernel\b|%x|process\.binding|\bimport\s*\(|\brequire\s*\(\s*(?:[^'"\s)]|['"][^'"]*['"]\s*[^\s)])|\brequire\s+[^'"\s])"#,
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
        "su" | "runuser" | "script" if !command_strings(&c.argv[1..]).is_empty() => {
            return Some("su -c and script -c run a command string through another shell")
        }
        "exec" if rest.is_empty() && reads_stdin_redirect(c) => {
            return Some("exec with a stdin redirect makes the shell read commands from a file")
        }
        _ => {}
    }
    let is_interp = OPAQUE.contains(&name)
        || name.starts_with("php")
        || name.starts_with("lua")
        || ANALYZED.iter().any(|i| name.starts_with(i));
    if is_interp && interpreter_reads_stdin(&rest, c) {
        return Some("an interpreter reads its code from stdin, a here-doc or a file redirect, so it cannot be checked");
    }
    let code_after_flag = || -> Option<String> {
        rest.iter()
            .position(|w| code_flag_tail(w).is_some())
            .map(|p| {
                format!(
                    "{} {}",
                    code_flag_tail(rest[p]).unwrap_or(""),
                    rest[p + 1..].join(" ")
                )
            })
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
        if let Some(p) = rest.iter().position(|w| *w == "-m") {
            match rest.get(p + 1).copied() {
                Some("code" | "pdb" | "runpy") => {
                    return Some("python -m code, pdb or runpy runs code the guard cannot see")
                }
                Some("timeit") => text.push_str(&rest[p + 2..].join(" ")),
                _ => {}
            }
        }
        for r in c.redirects.iter().filter(|r| r.op == "<<<") {
            text.push(' ');
            text.push_str(&r.target);
        }
        if code_rx().is_match(&text) {
            return Some(
                "inline code mentions a VCS CLI, a push or a merge, so it cannot be checked",
            );
        }
        if exec_rx().is_match(&text) {
            return Some(
                "inline code runs a command (os.system, subprocess, exec), so it cannot be checked",
            );
        }
        if dynamic_rx().is_match(&text) {
            return Some(
                "inline code builds a call at runtime (__import__, getattr, eval, a computed require, send), so it cannot be checked",
            );
        }
    }
    None
}

fn reads_stdin_redirect(c: &SimpleCmd) -> bool {
    c.redirects.iter().any(|r| {
        let op = r.op.trim_start_matches('0');
        matches!(op, "<" | "<<" | "<<-" | "<<<")
    })
}

/// An interpreter with no code flag and no script reads its code from stdin ("-", a pipe, a
/// here-doc or a redirect). Version and help flags are not code.
fn interpreter_reads_stdin(rest: &[&str], c: &SimpleCmd) -> bool {
    if rest.iter().any(|w| code_flag_tail(w).is_some()) {
        return false;
    }
    if reads_stdin_redirect(c) {
        return true;
    }
    let value_flags = ["-W", "-X", "-r", "--require", "--import", "--loader", "-C"];
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if w == "-" {
            return true;
        }
        if w == "-m" {
            return false;
        }
        if value_flags.contains(&w) {
            i += 2;
            continue;
        }
        if !w.starts_with('-') {
            return false;
        }
        i += 1;
    }
    !rest
        .iter()
        .any(|w| matches!(*w, "-V" | "-VV" | "--version" | "-v" | "--help" | "-h"))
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
    let lead = vcs_lead(&rest);
    let pos = lead.pos;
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

/// gh, glab and hub subcommands other than api: an explicit read-only set plus the write
/// allowlist (PR create with its base checked, issue create, comments, review without approve,
/// a PR title or body edit). Everything else is an ask; merge and main denies still win.
pub fn vcs_cli_problem(c: &SimpleCmd) -> Option<Check> {
    let name = c.name();
    if !VCS_CLIS.contains(&name) {
        return None;
    }
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let lead = vcs_lead(&rest);
    let flag_ask = Check::Ask(
        "a flag before the subcommand verb can fake it (gh pr --body view merge). Put flags after the verb.",
    );
    let Some(group) = lead.pos.first().copied() else {
        // gh --version, gh --help are fine; any other flag alone is not a known command.
        return lead.flag_before_group.then_some(flag_ask);
    };
    if lead.flag_before_group {
        return Some(flag_ask);
    }
    if group == "api" {
        return None; // checked as a host request
    }
    let verb = lead.pos.get(1).copied();
    const READ_GROUPS: [&str; 9] = [
        "whoami",
        "open",
        "status",
        "version",
        "help",
        "completion",
        "browse",
        "search",
        "ci-status",
    ];
    const READ_VERBS: [&str; 16] = [
        "view", "list", "ls", "status", "diff", "checks", "show", "browse", "search", "watch",
        "download", "checkout", "clone", "get", "check", "help",
    ];
    // A noun group alone prints help (gh pr); other bare groups act (hub fork, hub sync).
    const HELP_GROUPS: [&str; 28] = [
        "pulls",
        "issues",
        "repos",
        "releases",
        "labels",
        "branches",
        "logins",
        "notifications",
        "pr",
        "mr",
        "issue",
        "repo",
        "run",
        "release",
        "workflow",
        "label",
        "gist",
        "secret",
        "variable",
        "auth",
        "config",
        "alias",
        "extension",
        "codespace",
        "project",
        "cache",
        "ruleset",
        "org",
    ];
    if lead.flag_before_verb && !READ_GROUPS.contains(&group) && group != "pull-request" {
        return Some(flag_ask);
    }
    if READ_GROUPS.contains(&group) || (verb.is_none() && HELP_GROUPS.contains(&group)) {
        return None;
    }
    if verb.is_some_and(|v| READ_VERBS.contains(&v)) && !(group == "auth" && verb != Some("status"))
    {
        return None;
    }
    let has = |f: &[&str]| {
        rest.iter()
            .any(|w| f.iter().any(|x| w == x || w.starts_with(&format!("{x}="))))
    };
    match (group, verb) {
        ("pr" | "mr" | "pulls", Some("create"))
        | ("issue" | "issues", Some("create"))
        | ("pull-request", _) => None,
        ("pr" | "pulls" | "issue" | "issues", Some("comment"))
        | ("mr" | "issue", Some("note"))
        | ("comment", _) => None,
        ("pr", Some("review")) => {
            // -a, and any short bundle with an a in it (-ab lgtm), is --approve.
            let bundled_a = rest.iter().any(|w| {
                w.starts_with('-')
                    && !w.starts_with("--")
                    && !w.starts_with("-R")
                    && w[1..].contains('a')
            });
            if has(&["--approve"]) || bundled_a {
                Some(Check::Ask("approving a PR is the owner's call"))
            } else {
                None
            }
        }
        ("pr", Some("edit")) => {
            let ok = ["--title", "-t", "--body", "-b", "--body-file", "-F", "--add-label", "--remove-label"];
            let mut i = 0;
            let mut fine = true;
            while i < rest.len() {
                let w = rest[i];
                if w.starts_with('-') {
                    let f = w.split('=').next().unwrap_or(w);
                    if !ok.contains(&f) && !matches!(f, "-R" | "--repo") {
                        fine = false;
                    }
                    if !w.contains('=') {
                        i += 1;
                    }
                }
                i += 1;
            }
            if fine {
                None
            } else {
                Some(Check::Ask("gh pr edit beyond title, body or labels is the owner's call"))
            }
        }
        _ => Some(Check::Ask(
            "this gh, glab or hub subcommand is not a known read or allowlisted write. Ask the owner.",
        )),
    }
}

fn is_branch_flag(w: &str) -> bool {
    matches!(w, "--base" | "-B" | "--target-branch" | "-b")
}

/// main or master (after refs/heads/, remotes/, origin/) is a deny; a variable is an ask.
pub fn base_value(v: &str) -> Option<Check> {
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
    let pos = vcs_lead(&rest).pos;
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

pub use crate::host_request::{host_write_problem, rc_env_assign};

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
    /// Branches a bare push goes to by config: remote.*.push destinations, and the upstream
    /// branch when push.default is upstream or tracking.
    fn push_targets(&self) -> Vec<String> {
        Vec::new()
    }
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
/// A push target that is a URL or a path (./x, ../x.git, /srv/x, ~/x, host:path, a://b), not a
/// remote name.
fn push_url_like(w: &str) -> bool {
    w.contains("://")
        || w.contains(':')
        || w.contains('/')
        || w.contains('\\')
        || w.starts_with('.')
        || w.starts_with('~')
}

pub fn push_problem(args: &[String], facts: &dyn RepoFacts) -> Option<&'static str> {
    let mut delete = false;
    let mut repo_opt: Option<String> = None;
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
                "repo" => {
                    repo_opt = v.map(str::to_string).or_else(|| args.get(i + 1).cloned());
                    if v.is_none() {
                        i += 1;
                    }
                }
                "push-option" if v.is_none() => i += 1,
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
    if let Some(repo) = pos.first().or(repo_opt.as_ref()) {
        if push_url_like(repo) {
            return Some("pushes to a URL or a path, not a configured remote, so the after-check cannot compare it. Push to origin.");
        }
    }
    let mut refspecs: Vec<String> = pos.iter().skip(1).cloned().collect();
    if refspecs.iter().any(|r| {
        let src = r.trim_start_matches('+').split(':').next().unwrap_or("");
        src.len() >= 7 && src.len() <= 64 && src.chars().all(|c| c.is_ascii_hexdigit())
    }) {
        return Some("a raw commit SHA refspec pushes a commit no branch names. Push your kojo/ branch by name.");
    }
    if delete {
        refspecs = refspecs
            .into_iter()
            .map(|r| format!(":{}", r.trim_start_matches(':')))
            .collect();
    }
    refspecs.extend(extra_refs);
    if refspecs.is_empty() {
        if facts
            .push_targets()
            .iter()
            .any(|t| protected_branch(t) || t.contains('*'))
        {
            return Some("this push has no refspec, and the repo config (remote.*.push or the upstream with push.default) sends it to main or staging. Name your own kojo/ branch.");
        }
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
    fn unwraps_kojo_sandbox_exec_and_start() {
        for verb in ["exec", "start"] {
            let v = parse(&format!(
                "/usr/bin/kojo sandbox {verb} --run r --root /t -- env A=1 gh pr merge 3"
            ));
            assert!(v.iter().any(|c| c.line() == "gh pr merge 3"), "{v:?}");
        }
        let v = parse("kojo sandbox teardown --run r --reason post-merge");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].argv.len(), 7);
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
