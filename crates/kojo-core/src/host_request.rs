//! Parse-then-decide for requests to a git host API.
//!
//! Every HTTP client call (curl, wget, httpie-style clients) and every VCS CLI api call is
//! parsed into one [HostRequest]: method, decoded path, decoded body fields, GraphQL text and
//! the parts that could not be read. [decide] then allows only a plain read or an allowlisted
//! write. Anything not fully parsed is an ask; a write that is parsed but not allowlisted is a
//! deny. No host names: a git host is recognized by its API path shape.

use crate::shell::{base_value, is_vcs_cli, Check, SimpleCmd};
use serde_json::{Map, Value};

/// One request to a host API, as far as the guard could read it.
#[derive(Debug, Default, Clone)]
pub struct HostRequest {
    /// Uppercase method when given (-X, --method, a positional METHOD).
    pub method: Option<String>,
    /// The raw target word (URL or endpoint), when one was found.
    pub target: Option<String>,
    /// Decoded, dot-normalized, lowercase API path without host or api/vN prefix.
    pub path: Option<String>,
    /// Decoded body fields (JSON object or form fields).
    pub fields: Map<String, Value>,
    /// True when the request carries a body (data, fields, upload).
    pub has_body: bool,
    /// True when a body piece must go to the query string instead (curl -G).
    pub get_query: bool,
    /// Parts that could not be read. Any of these makes the request an ask.
    pub unknowns: Vec<String>,
    /// Parts that make the request unreadable wherever it points (a config file).
    pub hard: Vec<String>,
    /// True for VCS CLI api calls: always aimed at the git host.
    pub vcs_api: bool,
    /// How many targets beyond the first were named (several URLs, a repeated --url).
    pub extra_targets: usize,
    /// True when the client follows redirects (curl -L, httpie --follow).
    pub follow: bool,
    /// True when the client does not expand {} and [] in URLs (curl -g).
    pub globoff: bool,
    /// True for curl and wget, which read a default config file (curlrc, wgetrc).
    pub config_client: bool,
    /// True when that default config file is switched off (curl -q first, wget --no-config first).
    pub no_config: bool,
}

const HTTP_CLIENTS: [&str; 6] = ["curl", "wget", "http", "https", "xh", "xhs"];
/// Commands that may carry a URL without sending a request (VCS CLIs are checked on their own).
const NOT_CLIENTS: [&str; 3] = ["git", "echo", "printf"];

/// Percent-decode once. Err on a broken escape, non-UTF-8 bytes, or a '%' left after decoding.
pub fn pct_decode(s: &str, plus_is_space: bool) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3).ok_or("a broken percent escape")?;
                let v = u8::from_str_radix(hex, 16).map_err(|_| "a broken percent escape")?;
                out.push(v);
                i += 3;
            }
            b'+' if plus_is_space => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    let d = String::from_utf8(out).map_err(|_| "percent escapes that are not UTF-8")?;
    if d.contains('%') {
        return Err("a percent sign left after decoding (double encoding)".into());
    }
    Ok(d)
}

/// Decoded, lowercase, dot-normalized API path of a URL or endpoint word.
pub fn api_path(target: &str) -> Result<String, String> {
    let mut p = target.trim();
    let mut had_host = false;
    if let Some(i) = p.find("://") {
        p = p[i + 3..].split_once('/').map(|(_, r)| r).unwrap_or("");
        had_host = true;
    }
    let p = p.split(['?', '#']).next().unwrap_or("");
    let mut p = pct_decode(p, false)?;
    if p.contains('\\') {
        return Err("a backslash in the path".into());
    }
    if !had_host && !p.starts_with('/') {
        // curl accepts host/path without a scheme: a first segment with a dot or a port is a host.
        let first = p.split('/').next().unwrap_or("");
        if first.contains('.') || first.contains(':') {
            p = p[first.len()..].to_string();
        }
    }
    let mut segs: Vec<String> = Vec::new();
    for s in p.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            s => segs.push(s.to_ascii_lowercase()),
        }
    }
    // Every candidate API root anywhere in the path (a host under a sub-path, or a decoy root
    // in front of the real one): api/<version>, api/graphql, _apis, rest/<name>/<version>,
    // a/{changes,projects,accounts,groups}, changes, and projects when no earlier host segment
    // owns it. Each candidate drops everything up to its root. The first candidate that is a
    // host path wins, so a decoy root cannot hide the real one.
    let mut cands: Vec<Vec<String>> = Vec::new();
    for i in 0..segs.len() {
        let next = segs.get(i + 1).map(String::as_str);
        let cut = match segs[i].as_str() {
            "api" if next.is_some_and(is_version) => Some(i + 2),
            "api" if next == Some("graphql") => Some(i + 1),
            "_apis" => Some(i + 1),
            "rest" if segs.get(i + 2).is_some_and(|s| is_version(s)) => Some(i + 3),
            "a" if matches!(next, Some("changes" | "projects" | "accounts" | "groups")) => {
                Some(i + 1)
            }
            "changes" => Some(i),
            "projects" if !segs[..i].iter().any(|s| is_host_path(s)) => Some(i),
            _ => None,
        };
        if let Some(c) = cut {
            cands.push(segs[c..].to_vec());
        }
    }
    let mut bare = segs.clone();
    if bare.first().map(String::as_str) == Some("api") {
        bare.remove(0);
    }
    cands.push(bare);
    let cands: Vec<String> = cands
        .into_iter()
        .map(|mut s| {
            // A leading auth prefix (a/changes/...) and API version segment (v3, 2.0, latest).
            if s.len() > 1
                && s[0] == "a"
                && matches!(
                    s[1].as_str(),
                    "changes" | "projects" | "accounts" | "groups"
                )
            {
                s.remove(0);
            }
            if s.first().is_some_and(|x| is_version(x)) {
                s.remove(0);
            }
            s.join("/")
        })
        .collect();
    let pick = cands
        .iter()
        .find(|p| is_host_path(p))
        .or(cands.first())
        .cloned()
        .unwrap_or_default();
    Ok(pick)
}

fn is_version(s: &str) -> bool {
    if s == "latest" {
        return true;
    }
    let d = s.strip_prefix('v').unwrap_or(s);
    !d.is_empty()
        && d.chars().next().is_some_and(|c| c.is_ascii_digit())
        && d.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// A path shaped like a git host API (the common REST and GraphQL path shapes).
pub fn is_host_path(p: &str) -> bool {
    let mut it = p.split('/');
    let first = it.next().unwrap_or("");
    let second = it.next().unwrap_or("");
    // git and changes are common words: git/repositories (an _apis host) and changes/<id> only.
    match first {
        "git" => return second == "repositories",
        "changes" => return !second.is_empty(),
        _ => {}
    }
    matches!(
        first,
        "repos"
            | "orgs"
            | "user"
            | "users"
            | "graphql"
            | "query"
            | "projects"
            | "groups"
            | "repositories"
            | "gists"
            | "teams"
            | "enterprises"
            | "installation"
            | "app"
            | "admin"
            | "markdown"
            | "accounts"
    )
}

fn looks_host(word: &str) -> bool {
    let w = word.to_ascii_lowercase();
    if !(w.contains("://") || w.contains("/repos") || w.contains("graphql") || w.contains('%')) {
        return false;
    }
    match api_path(word) {
        Ok(p) => is_host_path(&p),
        Err(_) => true,
    }
}

/// Insert a body or form field; a repeated name is ambiguous (which one wins differs by server).
fn put_field(req: &mut HostRequest, k: String, v: Value) {
    if req.fields.contains_key(&k) {
        req.unknowns.push(format!("the field {k} is given twice"));
    }
    req.fields.insert(k, v);
}

/// True when any JSON object in the text repeats a key (keys compared after decoding escapes).
fn has_duplicate_keys(s: &str) -> bool {
    enum Level {
        Obj(std::collections::HashSet<String>, bool),
        Arr,
    }
    let b: Vec<char> = s.chars().collect();
    let mut st: Vec<Level> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            '"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != '"' {
                    if b[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                let end = i.min(b.len() - 1);
                let lit: String = b[start..=end].iter().collect();
                if let Some(Level::Obj(set, expect)) = st.last_mut() {
                    if *expect {
                        let key = serde_json::from_str::<String>(&lit).unwrap_or(lit);
                        if !set.insert(key) {
                            return true;
                        }
                        *expect = false;
                    }
                }
            }
            '{' => st.push(Level::Obj(Default::default(), true)),
            '[' => st.push(Level::Arr),
            '}' | ']' => {
                st.pop();
            }
            ',' => {
                if let Some(Level::Obj(_, expect)) = st.last_mut() {
                    *expect = true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn add_piece(req: &mut HostRequest, pieces: &mut Vec<String>, v: &str) {
    req.has_body = true;
    pieces.push(v.to_string());
}

/// Decode body pieces into fields. JSON when the body is one JSON value, else form fields.
fn decode_body(req: &mut HostRequest, pieces: &[String]) {
    if pieces.is_empty() {
        return;
    }
    let joined = pieces.join("&");
    let t = joined.trim_start();
    if t.starts_with('{') || t.starts_with('[') || t.starts_with('"') {
        if pieces.len() > 1 {
            req.unknowns
                .push("several body pieces mixed with JSON".into());
            return;
        }
        if has_duplicate_keys(t) {
            req.unknowns.push("a JSON body that repeats a key".into());
        }
        match serde_json::from_str::<Value>(t) {
            Ok(Value::Object(m)) => req.fields.extend(m),
            Ok(_) => req
                .unknowns
                .push("a JSON body that is not an object".into()),
            Err(_) => req.unknowns.push("a body that is not valid JSON".into()),
        }
        return;
    }
    for kv in joined.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match (pct_decode(k, true), pct_decode(v, true)) {
            (Ok(k), Ok(v)) => {
                if k.contains('[') {
                    req.unknowns.push("a nested form field".into());
                }
                put_field(req, k, Value::String(v));
            }
            _ => req
                .unknowns
                .push("a form field that cannot be decoded".into()),
        }
    }
}

fn set_target(req: &mut HostRequest, w: &str) {
    if req.target.is_none() {
        req.target = Some(w.to_string());
    } else {
        req.unknowns.push("more than one URL".into());
        req.extra_targets += 1;
    }
}

/// Why a write target is not the one canonical form, scheme://host/path, with exactly two
/// slashes after the scheme and no glob characters (unless globbing is off).
fn url_shape_problem(t: &str, globoff: bool) -> Option<&'static str> {
    let Some((scheme, rest)) = t.split_once("://") else {
        return Some("a write target that is not scheme://host/");
    };
    let scheme_ok = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if !scheme_ok || rest.starts_with('/') || host.is_empty() {
        return Some("a write target that is not scheme://host/ with two slashes");
    }
    if t.chars().any(|c| c.is_whitespace() || c == '\\') {
        return Some("a write target with whitespace or a backslash");
    }
    if !globoff && t.contains(['{', '}', '[', ']']) {
        return Some(
            "a write target with glob characters, which the client expands into other URLs",
        );
    }
    None
}

/// curl: short flags may be bundled (-sXPOST, -fsSLX POST); long flags take the next word.
fn parse_curl(rest: &[&str], req: &mut HostRequest) {
    const NOVAL: &str = "sSfLikvgGINq46#0jlnpRZOJ:";
    const VAL: &str = "XHdFoueAbcmwxTKrECDyYzUQtP";
    const LONG_NOVAL: [&str; 26] = [
        "--silent",
        "--show-error",
        "--fail",
        "--fail-with-body",
        "--location",
        "--include",
        "--insecure",
        "--verbose",
        "--globoff",
        "--get",
        "--head",
        "--no-buffer",
        "--compressed",
        "--http1.1",
        "--http2",
        "--ipv4",
        "--ipv6",
        "--progress-bar",
        "--remote-name",
        "--remote-name-all",
        "--remote-header-name",
        "--no-progress-meter",
        "--tcp-nodelay",
        "--create-dirs",
        "--netrc",
        "--fail-early",
    ];
    const LONG_VAL: [&str; 33] = [
        "--request",
        "--header",
        "--data",
        "--data-raw",
        "--data-binary",
        "--data-ascii",
        "--data-urlencode",
        "--json",
        "--form",
        "--form-string",
        "--output",
        "--user",
        "--user-agent",
        "--referer",
        "--cookie",
        "--cookie-jar",
        "--max-time",
        "--connect-timeout",
        "--write-out",
        "--proxy",
        "--url",
        "--upload-file",
        "--config",
        "--retry",
        "--retry-delay",
        "--cacert",
        "--cert",
        "--key",
        "--resolve",
        "--connect-to",
        "--oauth2-bearer",
        "--range",
        "--url-query",
    ];
    req.config_client = true;
    req.no_config = matches!(rest.first(), Some(&"-q") | Some(&"--disable"));
    let mut pieces: Vec<String> = Vec::new();
    let mut i = 0;
    let apply = |req: &mut HostRequest, pieces: &mut Vec<String>, flag: &str, v: &str| match flag {
        "-X" | "--request" => req.method = Some(v.to_ascii_uppercase()),
        "-d" | "--data" | "--data-binary" | "--data-ascii" | "--json" => {
            if v.starts_with('@') {
                req.has_body = true;
                req.unknowns.push("a body read from a file or stdin".into());
            } else {
                add_piece(req, pieces, v);
            }
            if flag == "--json" && req.method.is_none() {
                req.method = Some("POST".into());
            }
        }
        "--data-raw" => add_piece(req, pieces, v),
        "--data-urlencode" => {
            let (name, content) = v.split_once('=').unwrap_or(("", v));
            if content.starts_with('@') || (!v.contains('=') && v.contains('@')) {
                req.has_body = true;
                req.unknowns.push("a body read from a file".into());
            } else if name.is_empty() {
                add_piece(req, pieces, content);
            } else {
                req.has_body = true;
                put_field(req, name.to_string(), Value::String(content.to_string()));
            }
        }
        "-F" | "--form" | "--form-string" => {
            req.has_body = true;
            let (k, val) = v.split_once('=').unwrap_or((v, ""));
            if flag != "--form-string" && (val.starts_with('@') || val.starts_with('<')) {
                req.unknowns.push("a form field read from a file".into());
            } else {
                put_field(req, k.to_string(), Value::String(val.to_string()));
            }
        }
        "-T" | "--upload-file" => {
            req.has_body = true;
            req.unknowns.push("an upload read from a file".into());
            if req.method.is_none() {
                req.method = Some("PUT".into());
            }
        }
        "-K" | "--config" => req
            .hard
            .push("a curl config file can set any URL, method or body".into()),
        "--url" => set_target(req, v),
        _ => {}
    };
    while i < rest.len() {
        let w = rest[i];
        let next = rest.get(i + 1).copied();
        if w == "--" {
            for t in &rest[i + 1..] {
                set_target(req, t);
            }
            break;
        }
        if let Some(long) = w.strip_prefix("--") {
            let (flag, inline) = match long.split_once('=') {
                Some((f, v)) => (format!("--{f}"), Some(v)),
                None => (w.to_string(), None),
            };
            if flag == "--next" {
                req.hard
                    .push("--next starts a second request the guard cannot follow".into());
            } else if flag == "--location-trusted" {
                req.hard
                    .push("--location-trusted follows a redirect and keeps the credentials".into());
            } else if flag == "--location" {
                req.follow = true;
            } else if flag == "--globoff" {
                req.globoff = true;
            }
            if flag == "--get" {
                req.get_query = true;
            } else if flag == "--head" {
                req.method.get_or_insert_with(|| "HEAD".into());
            }
            if flag.starts_with("--expand-")
                || flag == "--variable"
                || flag == "--request-target"
                || flag == "--path-as-is"
            {
                req.hard.push(format!(
                    "{flag} changes the request in ways the guard cannot follow"
                ));
                i += if inline.is_some() { 1 } else { 2 };
                continue;
            }
            if LONG_VAL.contains(&flag.as_str()) {
                let v = inline.or(next).unwrap_or("");
                apply(req, &mut pieces, &flag, v);
                i += if inline.is_some() { 1 } else { 2 };
                continue;
            }
            if !LONG_NOVAL.contains(&flag.as_str())
                && !matches!(flag.as_str(), "--next" | "--location-trusted" | "--disable")
            {
                req.unknowns.push(format!("an unknown curl flag {flag}"));
            }
            i += 1;
            continue;
        }
        if w.len() > 1 && w.starts_with('-') {
            let chars: Vec<char> = w[1..].chars().collect();
            let mut j = 0;
            let mut used_next = false;
            while j < chars.len() {
                let ch = chars[j];
                if ch == 'G' {
                    req.get_query = true;
                } else if ch == 'L' {
                    req.follow = true;
                } else if ch == 'g' {
                    req.globoff = true;
                } else if ch == ':' {
                    req.hard
                        .push("-: starts a second request the guard cannot follow".into());
                } else if ch == 'I' {
                    req.method.get_or_insert_with(|| "HEAD".into());
                }
                if VAL.contains(ch) {
                    let tail: String = chars[j + 1..].iter().collect();
                    let v = if tail.is_empty() {
                        used_next = true;
                        next.unwrap_or("").to_string()
                    } else {
                        tail
                    };
                    apply(req, &mut pieces, &format!("-{ch}"), &v);
                    break;
                }
                if !NOVAL.contains(ch) {
                    req.unknowns.push(format!("an unknown curl flag -{ch}"));
                }
                j += 1;
            }
            i += if used_next { 2 } else { 1 };
            continue;
        }
        set_target(req, w);
        i += 1;
    }
    if req.get_query {
        pieces.clear();
        req.has_body = false;
        req.fields.clear();
    }
    if req.target.is_none() {
        req.hard
            .push("curl with no URL can take its URL from a config file".into());
    }
    decode_body(req, &pieces);
}

fn parse_wget(rest: &[&str], req: &mut HostRequest) {
    const NOVAL: &str = "qvScNkKErpmbxFdh";
    const VAL: &str = "OoatTwUPB";
    let long_noval = [
        "--quiet",
        "--verbose",
        "--no-verbose",
        "--server-response",
        "--spider",
        "--no-check-certificate",
        "--continue",
        "--content-on-error",
        "--auth-no-challenge",
        "--no-cookies",
        "--no-config",
        "-nv",
        "-nc",
        "-nH",
        "-nd",
    ];
    let long_val = [
        "--method",
        "--body-data",
        "--post-data",
        "--header",
        "--output-document",
        "--output-file",
        "--user",
        "--password",
        "--http-user",
        "--http-password",
        "--user-agent",
        "--referer",
        "--tries",
        "--timeout",
        "--load-cookies",
        "--save-cookies",
        "--directory-prefix",
        "--ca-certificate",
        "--certificate",
        "--private-key",
    ];
    let mut pieces = Vec::new();
    // wget follows redirects unless told not to (--max-redirect=0).
    req.follow = true;
    req.config_client = true;
    req.no_config = rest.first() == Some(&"--no-config");
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        let next = rest.get(i + 1).copied();
        if long_noval.contains(&w) {
            i += 1;
            continue;
        }
        if w.starts_with("--") {
            let (flag, inline) = match w.split_once('=') {
                Some((f, v)) => (f, Some(v)),
                None => (w, None),
            };
            let step = if inline.is_some() { 1 } else { 2 };
            let v = inline.or(next).unwrap_or("");
            match flag {
                "--execute" | "--config" | "--input-file" => {
                    req.hard
                        .push("a wget config, command or URL file can change the request".into());
                    i += step;
                }
                "--body-file" | "--post-file" => {
                    req.has_body = true;
                    req.unknowns.push("a body read from a file".into());
                    if flag == "--post-file" {
                        req.method.get_or_insert_with(|| "POST".into());
                    }
                    i += step;
                }
                "--method" => {
                    req.method = Some(v.to_ascii_uppercase());
                    i += step;
                }
                "--post-data" | "--body-data" => {
                    add_piece(req, &mut pieces, v);
                    if flag == "--post-data" {
                        req.method.get_or_insert_with(|| "POST".into());
                    }
                    i += step;
                }
                "--max-redirect" => {
                    if v == "0" {
                        req.follow = false;
                    }
                    i += step;
                }
                f if long_val.contains(&f) => i += step,
                f => {
                    req.unknowns.push(format!("an unknown wget flag {f}"));
                    i += 1;
                }
            }
            continue;
        }
        if w.len() > 1 && w.starts_with('-') {
            let chars: Vec<char> = w[1..].chars().collect();
            let mut used_next = false;
            for (j, ch) in chars.iter().enumerate() {
                if *ch == 'e' || *ch == 'i' {
                    req.hard
                        .push("a wget command or URL file can change the request".into());
                    used_next = j + 1 == chars.len();
                    break;
                }
                if VAL.contains(*ch) {
                    used_next = j + 1 == chars.len();
                    break;
                }
                if !NOVAL.contains(*ch) {
                    req.unknowns.push(format!("an unknown wget flag -{ch}"));
                }
            }
            i += if used_next { 2 } else { 1 };
            continue;
        }
        set_target(req, w);
        i += 1;
    }
    if req.target.is_none() {
        req.hard
            .push("wget with no URL can take its URL from a config file".into());
    }
    decode_body(req, &pieces);
}

/// httpie-style clients (http, https, xh, xhs): [flags] [METHOD] URL [items].
fn parse_httpie(rest: &[&str], req: &mut HostRequest) {
    let noval = [
        "-j",
        "--json",
        "-f",
        "--form",
        "-v",
        "--verbose",
        "-b",
        "--body",
        "-h",
        "--headers",
        "-d",
        "--download",
        "-I",
        "--ignore-stdin",
        "-F",
        "--follow",
        "--check-status",
        "--offline",
        "-q",
        "--quiet",
        "-S",
        "--stream",
        "-4",
        "-6",
        "--https",
    ];
    let val = [
        "-p",
        "--print",
        "-a",
        "--auth",
        "-A",
        "--auth-type",
        "-o",
        "--output",
        "--pretty",
        "-s",
        "--style",
        "--timeout",
        "--verify",
        "--session",
        "--session-read-only",
        "--bearer",
    ];
    let mut pos: Vec<&str> = Vec::new();
    let mut ignore_stdin = false;
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if w.starts_with('-') && w.len() > 1 && !pos.is_empty() && pos.len() >= 2 {
            // items never start with '-'; a flag after the URL is still a flag
        }
        if w.starts_with('-') && w.len() > 1 {
            let (flag, inline) = match w.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f, Some(v)),
                _ => (w, None),
            };
            if flag == "-I" || flag == "--ignore-stdin" {
                ignore_stdin = true;
            }
            if flag == "-F" || flag == "--follow" {
                req.follow = true;
            }
            if flag == "--raw" {
                let v = inline.or(rest.get(i + 1).copied()).unwrap_or("");
                let mut pieces = vec![v.to_string()];
                req.has_body = true;
                decode_body(req, &std::mem::take(&mut pieces));
                i += if inline.is_some() { 1 } else { 2 };
                continue;
            }
            if val.contains(&flag) {
                i += if inline.is_some() { 1 } else { 2 };
                continue;
            }
            if !noval.contains(&flag) {
                req.unknowns.push(format!("an unknown flag {flag}"));
            }
            i += 1;
            continue;
        }
        pos.push(w);
        i += 1;
    }
    let mut items = pos.as_slice();
    if items.len() >= 2 && items[0].chars().all(|c| c.is_ascii_alphabetic()) {
        req.method = Some(items[0].to_ascii_uppercase());
        items = &items[1..];
    }
    if let Some((url, rest_items)) = items.split_first() {
        set_target(req, url);
        items = rest_items;
    }
    for it in items {
        if it.contains('\\') {
            req.unknowns.push("an escaped request item".into());
            continue;
        }
        let at = it.find([':', '=', '@']);
        let Some(p) = at else {
            req.unknowns
                .push(format!("a request item the guard cannot read ({it})"));
            continue;
        };
        let (name, tail) = it.split_at(p);
        if name.contains('[') {
            req.unknowns.push("a nested request item".into());
            continue;
        }
        if tail.starts_with(":=@") || tail.starts_with("=@") || tail.starts_with('@') {
            req.has_body = true;
            req.unknowns.push("a request item read from a file".into());
        } else if let Some(v) = tail.strip_prefix(":=") {
            req.has_body = true;
            match serde_json::from_str::<Value>(v) {
                Ok(j) => {
                    put_field(req, name.to_string(), j);
                }
                Err(_) => req
                    .unknowns
                    .push("a raw JSON item that does not parse".into()),
            }
        } else if tail.starts_with("==") || (tail.starts_with(':') && !tail.starts_with(":=")) {
            // query parameter or header
        } else if let Some(v) = tail.strip_prefix('=') {
            req.has_body = true;
            put_field(req, name.to_string(), Value::String(v.to_string()));
        }
    }
    let write = req
        .method
        .as_deref()
        .is_some_and(|m| !matches!(m, "GET" | "HEAD" | "OPTIONS"));
    if write && !req.has_body && !ignore_stdin {
        req.unknowns.push("the body may come from stdin".into());
    }
}

/// gh api, glab api, hub api: endpoint, -X, -f (string), -F (typed, @file), --input.
fn parse_vcs_api(rest: &[&str], req: &mut HostRequest) {
    req.vcs_api = true;
    let noval = [
        "--paginate",
        "--slurp",
        "-i",
        "--include",
        "--silent",
        "--verbose",
        "-t",
        "--flat",
        "--obey-ratelimit",
    ];
    let val = [
        "-H",
        "--header",
        "-q",
        "--jq",
        "--template",
        "--hostname",
        "-p",
        "--preview",
        "--cache",
        "-R",
        "--repo",
    ];
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        let next = rest.get(i + 1).copied();
        if w.starts_with('-') && w.len() > 1 {
            let (flag, inline): (String, Option<String>) =
                if let Some((f, v)) = w.split_once('=').filter(|_| w.starts_with("--")) {
                    (f.to_string(), Some(v.to_string()))
                } else if !w.starts_with("--") && w.len() > 2 {
                    (w[..2].to_string(), Some(w[2..].to_string()))
                } else {
                    (w.to_string(), None)
                };
            let step = if inline.is_some() { 1 } else { 2 };
            let v = inline
                .clone()
                .or(next.map(String::from))
                .unwrap_or_default();
            match flag.as_str() {
                "-X" | "--method" => {
                    req.method = Some(v.to_ascii_uppercase());
                    i += step;
                }
                "-f" | "--raw-field" | "-F" | "--field" => {
                    req.has_body = true;
                    let (k, val) = v.split_once('=').unwrap_or((v.as_str(), ""));
                    if k.contains('[') {
                        req.unknowns.push("a nested field".into());
                    } else if (flag == "-F" || flag == "--field") && val.starts_with('@') {
                        req.unknowns.push("a field read from a file".into());
                    } else {
                        let typed = if flag == "-F" || flag == "--field" {
                            match val {
                                "true" => Value::Bool(true),
                                "false" => Value::Bool(false),
                                "null" => Value::Null,
                                n if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
                                    serde_json::from_str(n).unwrap_or(Value::String(n.into()))
                                }
                                s => Value::String(s.into()),
                            }
                        } else {
                            Value::String(val.into())
                        };
                        put_field(req, k.to_string(), typed);
                    }
                    i += step;
                }
                "--input" => {
                    req.has_body = true;
                    req.unknowns.push("a body read from a file".into());
                    i += step;
                }
                f if val.contains(&f) => i += step,
                f if noval.contains(&f) && inline.is_none() => i += 1,
                f => {
                    req.unknowns.push(format!("an unknown api flag {f}"));
                    i += 1;
                }
            }
            continue;
        }
        set_target(req, w);
        i += 1;
    }
    // With an explicit GET or HEAD, -f and -F fields are query parameters, not a body.
    if matches!(req.method.as_deref(), Some("GET" | "HEAD")) {
        req.has_body = false;
    }
}

const DENY_MUTATIONS: [&str; 16] = [
    "createcommitonbranch",
    "updateref",
    "updaterefs",
    "createref",
    "deleteref",
    "mergebranch",
    "mergepullrequest",
    "enqueuepullrequest",
    "enablepullrequestautomerge",
    "updatepullrequestbranch",
    "createbranchprotectionrule",
    "updatebranchprotectionrule",
    "deletebranchprotectionrule",
    "updaterepository",
    "deleterepository",
    "archiverepository",
];
const ALLOW_MUTATIONS: [&str; 6] = [
    "addcomment",
    "createissue",
    "createpullrequest",
    "addpullrequestreview",
    "addpullrequestreviewcomment",
    "addreaction",
];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Name(String),
    Var(String),
    Str(String),
    Num,
    P(char),
    Spread,
}

fn gql_tokens(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() || ch == ',' || ch == '\u{feff}' {
            i += 1;
        } else if ch == '#' {
            // A comment ends at \n or \r.
            while i < c.len() && c[i] != '\n' && c[i] != '\r' {
                i += 1;
            }
        } else if ch == '_' || ch.is_ascii_alphabetic() {
            let st = i;
            while i < c.len() && (c[i] == '_' || c[i].is_ascii_alphanumeric()) {
                i += 1;
            }
            out.push(Tok::Name(c[st..i].iter().collect()));
        } else if ch == '$' {
            i += 1;
            let st = i;
            while i < c.len() && (c[i] == '_' || c[i].is_ascii_alphanumeric()) {
                i += 1;
            }
            out.push(Tok::Var(c[st..i].iter().collect()));
        } else if ch == '-' || ch.is_ascii_digit() {
            i += 1;
            while i < c.len()
                && (c[i].is_ascii_alphanumeric() || c[i] == '.' || c[i] == '-' || c[i] == '+')
            {
                i += 1;
            }
            out.push(Tok::Num);
        } else if ch == '.' {
            if c.get(i + 1) == Some(&'.') && c.get(i + 2) == Some(&'.') {
                out.push(Tok::Spread);
                i += 3;
            } else {
                return Err("a stray dot".into());
            }
        } else if ch == '"' {
            if c.get(i + 1) == Some(&'"') && c.get(i + 2) == Some(&'"') {
                i += 3;
                let st = i;
                loop {
                    if i + 2 >= c.len() + 2 && i >= c.len() {
                        return Err("an unterminated block string".into());
                    }
                    if c.get(i) == Some(&'"')
                        && c.get(i + 1) == Some(&'"')
                        && c.get(i + 2) == Some(&'"')
                    {
                        break;
                    }
                    i += 1;
                }
                out.push(Tok::Str(c[st..i].iter().collect()));
                i += 3;
                continue;
            }
            i += 1;
            let mut s = String::new();
            loop {
                let Some(&x) = c.get(i) else {
                    return Err("an unterminated string".into());
                };
                i += 1;
                match x {
                    '"' => break,
                    '\\' => {
                        let e = *c.get(i).ok_or("a broken escape")?;
                        i += 1;
                        match e {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            'b' | 'f' => {}
                            '"' | '\\' | '/' => s.push(e),
                            'u' => {
                                let h: String =
                                    c.get(i..i + 4).ok_or("a broken escape")?.iter().collect();
                                let v =
                                    u32::from_str_radix(&h, 16).map_err(|_| "a broken escape")?;
                                s.push(char::from_u32(v).ok_or("a broken escape")?);
                                i += 4;
                            }
                            _ => return Err("an unknown escape".into()),
                        }
                    }
                    x => s.push(x),
                }
            }
            out.push(Tok::Str(s));
        } else if "{}()[]:=@!|&".contains(ch) {
            out.push(Tok::P(ch));
            i += 1;
        } else {
            return Err(format!("a character GraphQL does not allow ({ch})"));
        }
    }
    Ok(out)
}

/// Index just past the group that opens at t[i] (one of ( [ {).
fn skip_group(t: &[Tok], i: usize) -> Result<usize, String> {
    let mut depth = 0i32;
    let mut j = i;
    while j < t.len() {
        match t[j] {
            Tok::P('(') | Tok::P('[') | Tok::P('{') => depth += 1,
            Tok::P(')') | Tok::P(']') | Tok::P('}') => {
                depth -= 1;
                if depth == 0 {
                    return Ok(j + 1);
                }
            }
            _ => {}
        }
        j += 1;
    }
    Err("unbalanced brackets".into())
}

/// One top-level mutation field: its real name (aliases resolved) and its argument tokens.
#[derive(Debug, Clone)]
pub struct MutationField {
    pub name: String,
    args: Vec<Tok>,
}

/// Every top-level field of every mutation operation in a GraphQL document.
pub fn mutation_fields(doc: &str) -> Result<(Vec<MutationField>, bool), String> {
    let t = gql_tokens(doc)?;
    let mut out = Vec::new();
    let mut any_mutation = false;
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            Tok::P('{') => i = skip_group(&t, i)?,
            Tok::Name(n) if n == "query" || n == "subscription" || n == "fragment" => {
                while i < t.len() && t[i] != Tok::P('{') {
                    if t[i] == Tok::P('(') {
                        i = skip_group(&t, i)?;
                    } else {
                        i += 1;
                    }
                }
                if i >= t.len() {
                    return Err("an operation without a selection set".into());
                }
                i = skip_group(&t, i)?;
            }
            Tok::Name(n) if n == "mutation" => {
                any_mutation = true;
                i += 1;
                if matches!(t.get(i), Some(Tok::Name(_))) {
                    i += 1; // operation name: never a field
                }
                if t.get(i) == Some(&Tok::P('(')) {
                    i = skip_group(&t, i)?;
                }
                if t.get(i) == Some(&Tok::P('@')) {
                    return Err("a directive on a mutation".into());
                }
                if t.get(i) != Some(&Tok::P('{')) {
                    return Err("a mutation without a selection set".into());
                }
                let end = skip_group(&t, i)?;
                let mut j = i + 1;
                while j < end - 1 {
                    match &t[j] {
                        Tok::Spread => {
                            return Err("a fragment spread at the top of a mutation".into())
                        }
                        Tok::Name(first) => {
                            let mut name = first.clone();
                            j += 1;
                            if t.get(j) == Some(&Tok::P(':')) {
                                match t.get(j + 1) {
                                    Some(Tok::Name(real)) => name = real.clone(),
                                    _ => return Err("an alias without a field".into()),
                                }
                                j += 2;
                            }
                            let mut args = Vec::new();
                            if t.get(j) == Some(&Tok::P('(')) {
                                let e = skip_group(&t, j)?;
                                args = t[j + 1..e - 1].to_vec();
                                j = e;
                            }
                            if t.get(j) == Some(&Tok::P('@')) {
                                return Err("a directive on a mutation field".into());
                            }
                            if t.get(j) == Some(&Tok::P('{')) {
                                j = skip_group(&t, j)?;
                            }
                            out.push(MutationField { name, args });
                        }
                        _ => return Err("a mutation field the guard cannot read".into()),
                    }
                }
                i = end;
            }
            _ => return Err("a GraphQL document the guard cannot read".into()),
        }
    }
    Ok((out, any_mutation))
}

/// The value of key in an argument token list: (string literal or variable name).
fn arg_value(args: &[Tok], key: &str) -> Option<Result<String, String>> {
    let mut i = 0;
    while i + 2 < args.len() + 1 {
        if let (Some(Tok::Name(k)), Some(Tok::P(':'))) = (args.get(i), args.get(i + 1)) {
            if k == key {
                return Some(match args.get(i + 2) {
                    Some(Tok::Str(s)) => Ok(s.clone()),
                    Some(Tok::Var(v)) => Err(v.clone()),
                    _ => Err(String::new()),
                });
            }
        }
        i += 1;
    }
    None
}

fn var_lookup<'a>(vars: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    vars.and_then(|v| v.get(name))
}

/// createPullRequest: baseRefName must be a visible branch that is not main or master.
fn create_pr_base(f: &MutationField, vars: Option<&Value>) -> Option<Check> {
    let ask =
        Check::Ask("createPullRequest without a visible baseRefName. Pass baseRefName staging.");
    let base: Option<Value> = match arg_value(&f.args, "baseRefName") {
        Some(Ok(s)) => Some(Value::String(s)),
        Some(Err(v)) if !v.is_empty() => var_lookup(vars, &v).cloned(),
        Some(Err(_)) => None,
        None => match arg_value(&f.args, "input") {
            Some(Err(v)) if !v.is_empty() => var_lookup(vars, &v)
                .and_then(|i| i.get("baseRefName"))
                .cloned(),
            _ => None,
        },
    };
    match base {
        Some(Value::String(s)) => base_value(&s),
        _ => Some(ask),
    }
}

/// The event of an addPullRequestReview field as a visible literal: written in the query, or a
/// variable whose value is a string in the request's variables (also inside an input object
/// variable). None when it is missing, hidden or not a string.
/// Key and value-start index of every depth-0 `name: value` pair in a token list.
fn top_pairs(t: &[Tok]) -> Vec<(&str, usize)> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::P('{' | '[' | '(') => depth += 1,
            Tok::P('}' | ']' | ')') => depth -= 1,
            Tok::Name(k) if depth == 0 && t.get(i + 1) == Some(&Tok::P(':')) => {
                out.push((k.as_str(), i + 2))
            }
            _ => {}
        }
    }
    out
}

/// The event of an addPullRequestReview field as a visible literal. Only the top-level `event`
/// key counts: a field argument, or a key of the top-level input object. A nested key is
/// ignored, and a repeated key is ambiguous. The value may be a literal, or a variable whose value
/// is a string (also inside an input object variable). None when missing, hidden or ambiguous.
fn review_event(f: &MutationField, vars: Option<&Value>) -> Option<String> {
    let lit = |t: Option<&Tok>| -> Option<String> {
        match t? {
            Tok::Name(n) => Some(n.to_ascii_uppercase()),
            Tok::Str(s) => Some(s.to_ascii_uppercase()),
            Tok::Var(v) => var_lookup(vars, v)?
                .as_str()
                .map(|s| s.to_ascii_uppercase()),
            _ => None,
        }
    };
    let top = top_pairs(&f.args);
    let mut events: Vec<usize> = top
        .iter()
        .filter(|(k, _)| *k == "event")
        .map(|(_, v)| *v)
        .collect();
    let inputs: Vec<usize> = top
        .iter()
        .filter(|(k, _)| *k == "input")
        .map(|(_, v)| *v)
        .collect();
    if inputs.len() != 1 {
        return None;
    }
    let iv = inputs[0];
    match f.args.get(iv)? {
        Tok::P('{') => {
            let mut depth = 0i32;
            let mut end = iv;
            for (j, tok) in f.args.iter().enumerate().skip(iv) {
                match tok {
                    Tok::P('{' | '[' | '(') => depth += 1,
                    Tok::P('}' | ']' | ')') => {
                        depth -= 1;
                        if depth == 0 {
                            end = j;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let inner = &f.args[iv + 1..end];
            events.extend(
                top_pairs(inner)
                    .into_iter()
                    .filter(|(k, _)| *k == "event")
                    .map(|(_, v)| iv + 1 + v),
            );
            if events.len() == 1 {
                lit(f.args.get(events[0]))
            } else {
                None
            }
        }
        Tok::Var(v) if events.is_empty() => var_lookup(vars, v)?
            .get("event")?
            .as_str()
            .map(|s| s.to_ascii_uppercase()),
        _ => None,
    }
}

fn graphql_decide(query: &str, vars: Option<&Value>) -> Option<Check> {
    if query.contains("\"\"\"") {
        return Some(Check::Ask(
            "a GraphQL block string (triple quotes), which can hide fields behind an escape. Use plain strings.",
        ));
    }
    if query.contains('\r') {
        return Some(Check::Ask(
            "a carriage return in a GraphQL query (a host may end a comment there). Use plain newlines.",
        ));
    }
    let (fields, any_mutation) = match mutation_fields(query) {
        Ok(x) => x,
        Err(_) => {
            return Some(Check::Ask(
                "a GraphQL document the guard cannot fully parse",
            ))
        }
    };
    if !any_mutation {
        return None;
    }
    if fields.is_empty() {
        return Some(Check::Ask("a GraphQL mutation with no readable fields"));
    }
    let mut ask = None;
    for f in &fields {
        let l = f.name.to_ascii_lowercase();
        if DENY_MUTATIONS.contains(&l.as_str()) {
            return Some(Check::Deny("this GraphQL mutation can move a branch, merge or delete. Only the owner does this."));
        }
        if !ALLOW_MUTATIONS.contains(&l.as_str()) {
            return Some(Check::Deny("GraphQL mutations are owner-only except comments, issues, reviews and creating a PR."));
        }
        if l == "createpullrequest" {
            match create_pr_base(f, vars) {
                Some(Check::Deny(w)) => return Some(Check::Deny(w)),
                Some(a) => ask = Some(a),
                None => {}
            }
        }
        if l == "addpullrequestreview" {
            match review_event(f, vars) {
                Some(e) if matches!(e.as_str(), "COMMENT" | "REQUEST_CHANGES") => {}
                Some(e) if e == "APPROVE" => {
                    ask = Some(Check::Ask("approving a PR is the owner's call"))
                }
                _ => {
                    ask = Some(Check::Ask(
                        "a review event the guard cannot see as a literal. Write event: COMMENT.",
                    ))
                }
            }
        }
    }
    ask
}

fn field_base(fields: &Map<String, Value>, key: &str) -> Option<Check> {
    match fields.get(key) {
        Some(Value::String(s)) => base_value(s),
        Some(_) => Some(Check::Ask("the PR base is not a plain branch name")),
        None => Some(Check::Ask(
            "a PR without a base goes to the default branch. Pass base staging.",
        )),
    }
}

/// The project part of a projects/... path: one to six plain names, none of them an endpoint word.
fn project_id(mid: &[&str]) -> bool {
    const RESERVED: [&str; 12] = [
        "merge_requests",
        "issues",
        "repository",
        "notes",
        "merge",
        "pipelines",
        "jobs",
        "variables",
        "hooks",
        "members",
        "protected_branches",
        "branches",
    ];
    (1..=6).contains(&mid.len()) && mid.iter().all(|s| !RESERVED.contains(s))
}

fn rest_decide(path: &str, method: &str, fields: &Map<String, Value>) -> Option<Check> {
    let s: Vec<&str> = path.split('/').collect();
    let num = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    let deny = Some(Check::Deny(
        "writes to the git host API are owner-only, except opening a PR or an issue, commenting and reviewing.",
    ));
    if method != "POST" {
        return deny;
    }
    match s.as_slice() {
        ["repos", _, _, "pulls"] => field_base(fields, "base"),
        ["repos", _, _, "issues"] => None,
        // A project id may be a path with the slash encoded (o%2Fr decodes to o/r).
        ["projects", mid @ .., "merge_requests"] if project_id(mid) => {
            field_base(fields, "target_branch")
        }
        ["projects", mid @ .., "issues"] if project_id(mid) => None,
        ["repos", _, _, "issues" | "pulls", n, "comments"] if num(n) => None,
        ["repos", _, _, "pulls", n, "reviews"] if num(n) => match fields.get("event") {
            Some(Value::String(e)) if e.eq_ignore_ascii_case("APPROVE") => {
                Some(Check::Ask("approving a PR is the owner's call"))
            }
            Some(Value::String(_)) | None => None,
            Some(_) => Some(Check::Ask("a review event the guard cannot read")),
        },
        ["projects", mid @ .., "issues" | "merge_requests", n, "notes"]
            if num(n) && project_id(mid) =>
        {
            None
        }
        _ => deny,
    }
}

/// Why an HTTP write is not fully parsed or not aimed at exactly one literal URL.
fn write_problem(req: &HostRequest) -> Option<&'static str> {
    if !req.unknowns.is_empty() {
        return Some("a write the guard cannot fully parse (a file body, an unknown flag, an escape or several URLs)");
    }
    if req.extra_targets > 0 {
        return Some("a write with more than one target");
    }
    if req.follow {
        return Some("a write that follows redirects can end up at another URL");
    }
    let t = req.target.as_deref()?;
    if req.vcs_api && !t.contains("://") {
        return None; // an endpoint, not a URL
    }
    url_shape_problem(t, req.globoff)
}

/// Allow only a plain read or an allowlisted write; ask for anything not fully parsed.
pub fn decide(req: &HostRequest) -> Option<Check> {
    let r = decide_core(req);
    if matches!(r, Some(Check::Deny(_))) {
        return r;
    }
    // curl and wget read a default config file (curlrc, wgetrc) that can change any request.
    // A write is only fully known when that file is switched off: curl -q as the first
    // argument, wget --no-config as the first argument.
    let method = req
        .method
        .as_deref()
        .unwrap_or(if req.has_body { "POST" } else { "GET" });
    let read = matches!(method, "GET" | "HEAD" | "OPTIONS") && !req.has_body;
    if req.config_client && !req.no_config && !read {
        return Some(Check::Ask(
            "a curl or wget write that does not switch off the default config file (curl -q first, wget --no-config first), which can change the request",
        ));
    }
    // A planted config file can turn a git host read into a write (-X, -d, --next), and the
    // ways to plant one are endless. So any curl or wget that names a git host, reads too,
    // must switch the config file off.
    if req.config_client && !req.no_config && names_git_host(req) {
        return Some(Check::Ask(
            "a curl or wget call to a git host that does not switch off the default config file (curl -q first, wget --no-config first), which can turn it into a write",
        ));
    }
    r
}

/// True when the request names a git host: a host API path, a host name with a label that
/// starts with git or a known VCS remote host, or targets the guard cannot all see.
fn names_git_host(req: &HostRequest) -> bool {
    if req.vcs_api || req.extra_targets > 0 {
        return true;
    }
    let Some(t) = req.target.as_deref() else {
        return false;
    };
    if t.contains('$') || api_path(t).map_or(true, |p| is_host_path(&p)) {
        return true;
    }
    let rest = t.split_once("://").map_or(t, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostname = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !hostname.contains('.') {
        return false;
    }
    hostname.split('.').any(|l| l.starts_with("git"))
        || crate::adapters::catalog(crate::adapters::Slot::Vcs)
            .flat_map(|s| s.remote_hosts.iter())
            .any(|h| hostname.contains(h))
}

fn decide_core(req: &HostRequest) -> Option<Check> {
    if !req.hard.is_empty() {
        return Some(Check::Ask(
            "a config or command file can change this request, so it cannot be checked",
        ));
    }
    let target = req.target.as_deref().filter(|t| !t.contains('$'));
    let path = match target.map(api_path) {
        Some(Ok(p)) => Some(p),
        Some(Err(_)) => {
            return Some(Check::Ask(
                "a URL path the guard cannot decode (percent or backslash escapes)",
            ))
        }
        None => None,
    };
    let host = req.vcs_api || path.as_deref().is_some_and(is_host_path);
    let method = req.method.clone().unwrap_or_else(|| {
        if req.has_body {
            "POST".into()
        } else {
            "GET".into()
        }
    });
    if method.contains('$') {
        return Some(Check::Ask(
            "the HTTP method is a variable, so the guard cannot see the write",
        ));
    }
    let read = matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") && !req.has_body;
    let Some(path) = path else {
        if read && req.unknowns.is_empty() {
            return None;
        }
        return Some(Check::Ask(
            "a request to a target the guard cannot see (a variable or no URL)",
        ));
    };
    let graphql_path = path == "graphql" || path.ends_with("/graphql") || path == "query";
    if !read {
        // A write to a git host endpoint that is not on the allowlist is denied whatever its
        // body says.
        if host && !graphql_path {
            if let Some(Check::Deny(w)) = rest_decide(&path, &method, &Map::new()) {
                return Some(Check::Deny(w));
            }
        }
        // Any other write must be fully parsed and aimed at one literal scheme://host/ target.
        if let Some(why) = write_problem(req) {
            return Some(Check::Ask(why));
        }
    }
    if !host {
        return None;
    }
    if !req.unknowns.is_empty() {
        return Some(Check::Ask("a git host request the guard cannot fully parse (a file body, an unknown flag or an escape)"));
    }
    let graphql = graphql_path;
    if graphql {
        let q = req.fields.get("query");
        return match q {
            Some(Value::String(q)) if q.contains('$') && q.contains("$SUBST") => Some(Check::Ask(
                "the GraphQL query comes from a substitution, so it cannot be checked",
            )),
            Some(Value::String(q)) if q.trim_start().starts_with('$') => Some(Check::Ask(
                "the GraphQL query is a variable, so it cannot be checked",
            )),
            Some(Value::String(q)) => {
                let vars = req.fields.get("variables").cloned().unwrap_or_else(|| {
                    let mut m = req.fields.clone();
                    m.remove("query");
                    Value::Object(m)
                });
                graphql_decide(q, Some(&vars))
            }
            Some(_) => Some(Check::Ask("a GraphQL query that is not a string")),
            None if read => None,
            None => Some(Check::Ask("a GraphQL request without a readable query")),
        };
    }
    if read {
        return None;
    }
    rest_decide(&path, &method, &req.fields)
}

/// Parse a simple command into a host request, when it is an HTTP client or a VCS api call.
pub fn parse(c: &SimpleCmd) -> Option<HostRequest> {
    let name = c.name();
    let rest: Vec<&str> = c.argv.iter().skip(1).map(String::as_str).collect();
    let mut req = HostRequest::default();
    match name {
        "curl" | "wget"
            if rest.iter().any(|w| {
                matches!(*w, "-V" | "--version" | "-h" | "--help" | "-M" | "--manual")
            }) =>
        {
            return None; // prints its version or help and exits
        }
        "curl" => parse_curl(&rest, &mut req),
        "wget" => parse_wget(&rest, &mut req),
        "http" | "https" | "xh" | "xhs" => parse_httpie(&rest, &mut req),
        n if is_vcs_cli(n) => {
            let p = rest.iter().position(|w| *w == "api")?;
            // Only an api call whose "api" is the subcommand (flags before it are global).
            let before = &rest[..p];
            if before.iter().any(|w| !w.starts_with('-'))
                && !before
                    .windows(2)
                    .any(|w| matches!(w[0], "-R" | "--repo" | "--hostname"))
            {
                return None;
            }
            parse_vcs_api(&rest[p + 1..], &mut req);
        }
        _ => return None,
    }
    Some(req)
}

/// An assignment that moves the place curl or wget reads its default config file from.
pub fn rc_env_assign(a: &str) -> bool {
    let name = a.split('=').next().unwrap_or("");
    a.contains('=') && matches!(name, "CURL_HOME" | "XDG_CONFIG_HOME" | "HOME" | "WGETRC")
}

/// Default-deny for git host writes. HTTP clients, VCS api calls, and any other command that
/// names a git host API URL (an unknown client) are checked.
pub fn host_write_problem(c: &SimpleCmd) -> Option<Check> {
    if matches!(c.name(), "curl" | "wget") && c.assigns.iter().any(|a| rc_env_assign(a)) {
        return Some(Check::Ask(
            "CURL_HOME, XDG_CONFIG_HOME, HOME or WGETRC points curl or wget at another default config file, which can change any request",
        ));
    }
    if let Some(req) = parse(c) {
        return decide(&req);
    }
    let name = c.name();
    if HTTP_CLIENTS.contains(&name) || NOT_CLIENTS.contains(&name) || is_vcs_cli(name) {
        return None;
    }
    if c.argv
        .iter()
        .skip(1)
        .any(|w| (w.contains("://") || w.contains('%')) && looks_host(w))
    {
        return Some(Check::Ask(
            "a command the guard cannot read is aimed at a git host API",
        ));
    }
    None
}
