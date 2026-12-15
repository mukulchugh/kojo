//! Per-station preflight (`kojo doctor --station <name>`) and the reachability probes
//! `kojo init` uses. Lists what a station can and cannot reach before its first card:
//! repo, tracker, CI, preview, queue (and signals for Watch). Probes are bounded and read-only.

use crate::adapters::{self, AdaptersConfig, Slot};
use serde_json::{json, Value};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What one station needs, by capability. Required means the station cannot run a card without it.
pub fn needs(station: &str) -> Option<Vec<(&'static str, bool)>> {
    let v: Vec<(&str, bool)> = match station {
        "desk" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", true),
            ("preview", false),
            ("queue", true),
        ],
        "spec" | "inquiry" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", false),
            ("preview", false),
            ("queue", false),
        ],
        "maker" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", true),
            ("preview", false),
            ("queue", true),
        ],
        "critic" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", true),
            ("preview", false),
            ("queue", false),
        ],
        "sentinel" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", true),
            ("preview", false),
            ("queue", false),
        ],
        "witness" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", false),
            ("preview", true),
            ("queue", false),
        ],
        "scribe" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", false),
            ("preview", false),
            ("queue", false),
        ],
        "recorder" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", true),
            ("preview", false),
            ("queue", false),
        ],
        "foreman" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", true),
            ("preview", false),
            ("queue", true),
        ],
        "watch" => vec![
            ("repo", true),
            ("tracker", true),
            ("ci", false),
            ("preview", false),
            ("queue", false),
            ("signals", true),
        ],
        _ => return None,
    };
    Some(v)
}

/// One preflight line.
#[derive(Debug, Clone)]
pub struct Reach {
    pub what: &'static str,
    pub required: bool,
    pub can: bool,
    pub detail: String,
    pub fix: Option<String>,
}

impl Reach {
    pub fn to_json(&self) -> Value {
        json!({"what": self.what, "required": self.required, "can": self.can, "detail": self.detail, "fix": self.fix})
    }
}

/// host and port of an http(s) URL, or host:port.
pub fn host_port(url: &str) -> Option<(String, u16)> {
    let (default, rest) = if let Some(r) = url.strip_prefix("https://") {
        (443, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (80, r)
    } else {
        (443, url)
    };
    let auth = rest.split(['/', '?', '#']).next()?;
    let auth = auth.rsplit('@').next()?;
    if auth.is_empty() {
        return None;
    }
    match auth.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            Some((h.to_string(), p.parse().ok()?))
        }
        _ => Some((auth.to_string(), default)),
    }
}

fn tcp_connect(h: &str, p: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (h, p)
        .to_socket_addrs()
        .map_err(|e| format!("{h} does not resolve ({e})"))?
        .collect();
    let mut last = String::from("no address");
    for a in addrs {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("{h}:{p} does not answer ({last})"))
}

/// Reachability within the timeout. http: a HEAD request must get an HTTP status line back.
/// https: curl must get any HTTP status (TCP only when curl is missing, and it says so).
/// Anything else: a TCP connect. Sends no credentials.
pub fn reachable(url: &str, timeout: Duration) -> Result<String, String> {
    let (h, p) = host_port(url).ok_or_else(|| format!("{url} is not a URL"))?;
    if url.starts_with("http://") {
        use std::io::{Read, Write};
        let mut s = tcp_connect(&h, p, timeout)?;
        let _ = s.set_read_timeout(Some(timeout));
        let _ = s.set_write_timeout(Some(timeout));
        s.write_all(format!("HEAD / HTTP/1.0\r\nHost: {h}\r\n\r\n").as_bytes())
            .map_err(|e| format!("{h}:{p} closed the connection ({e})"))?;
        let mut buf = [0u8; 12];
        let n = s
            .read(&mut buf)
            .map_err(|e| format!("{h}:{p} sent no HTTP answer ({e})"))?;
        return if buf[..n].starts_with(b"HTTP/") {
            Ok(format!("{h}:{p} answers HTTP"))
        } else {
            Err(format!("{h}:{p} sent no HTTP answer"))
        };
    }
    if url.starts_with("https://") {
        if on_path("curl") {
            let out = Command::new("curl")
                .args([
                    "-sS",
                    "-o",
                    "/dev/null",
                    "-I",
                    "-m",
                    &timeout.as_secs().max(1).to_string(),
                    "-w",
                    "%{http_code}",
                    url,
                ])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("curl did not start ({e})"))?;
            let code = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return if code != "000" && !code.is_empty() {
                Ok(format!("{h} answers HTTPS ({code})"))
            } else {
                let err = String::from_utf8_lossy(&out.stderr);
                Err(format!("{h} does not answer HTTPS ({})", err.trim()))
            };
        }
        return tcp_connect(&h, p, timeout)
            .map(|_| format!("{h}:{p} accepts TCP (TLS not checked: curl is not installed)"));
    }
    tcp_connect(&h, p, timeout).map(|_| format!("{h}:{p} accepts TCP"))
}

/// `git ls-remote --heads <url>` within the timeout, with prompts off. Ok(number of heads).
pub fn git_reachable(root: &Path, url: &str, timeout: Duration) -> Result<usize, String> {
    let mut child = crate::git::command(None)
        .args(["ls-remote", crate::git::UPLOAD_PACK, "--heads", "--", url])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git did not start ({e})"))?;
    let t = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let out = child.wait_with_output().map_err(|e| e.to_string())?;
                if st.success() {
                    return Ok(String::from_utf8_lossy(&out.stdout).lines().count());
                }
                let err = String::from_utf8_lossy(&out.stderr);
                let first = err
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("no answer");
                return Err(first.trim().to_string());
            }
            Ok(None) if t.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer in {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn env_missing(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|v| std::env::var_os(v).is_none())
        .cloned()
        .collect()
}

/// True when the first word of a command is an existing path or on PATH.
pub fn on_path(bin: &str) -> bool {
    let first = bin.split_whitespace().next().unwrap_or("");
    if first.contains('/') {
        return Path::new(first).is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(first).is_file()))
}

/// Endpoint a slot can be probed at: a webhook, or options.url.
fn endpoint(a: &adapters::AdapterRef) -> Option<String> {
    a.webhook.clone().or_else(|| {
        a.options
            .get("url")
            .and_then(Value::as_str)
            .map(String::from)
    })
}

fn slot_reach(
    what: &'static str,
    required: bool,
    slot: Slot,
    ad: &AdaptersConfig,
    timeout: Duration,
) -> Reach {
    let a = ad.get(slot);
    let mk = |can: bool, detail: String, fix: Option<String>| Reach {
        what,
        required,
        can,
        detail,
        fix,
    };
    if a.kind == "none" {
        return mk(
            false,
            format!("{what}: none configured"),
            Some(format!(
                "edit kojo.json: set adapters.{}.kind to the kind you use (or keep none if this station can work without it), then run kojo config",
                slot.name()
            )),
        );
    }
    let missing = env_missing(&a.env_vars);
    if !missing.is_empty() {
        return mk(
            false,
            format!(
                "{what}: {} needs env {} (not set here)",
                a.kind,
                missing.join(", ")
            ),
            Some(
                "export them in the runtime that runs this station (names only live in kojo.json)"
                    .into(),
            ),
        );
    }
    if let Some(c) = &a.command {
        return if on_path(c) {
            mk(
                true,
                format!(
                    "{what}: {} via command {}",
                    a.kind,
                    c.split_whitespace().next().unwrap_or("")
                ),
                None,
            )
        } else {
            mk(
                false,
                format!("{what}: {} command {} is not on PATH", a.kind, c),
                Some(format!(
                    "install it or fix adapters.{}.command",
                    slot.name()
                )),
            )
        };
    }
    match endpoint(a) {
        Some(u) => match reachable(&u, timeout) {
            Ok(d) => mk(true, format!("{what}: {} ({d})", a.kind), None),
            Err(e) => mk(
                false,
                format!("{what}: {} {e}", a.kind),
                Some(format!(
                    "check the network or adapters.{}.options.url / webhook",
                    slot.name()
                )),
            ),
        },
        None => mk(
            true,
            format!(
                "{what}: {} configured (no endpoint to probe; credentials, if any, are set)",
                a.kind
            ),
            None,
        ),
    }
}

/// Everything a station can and cannot reach. Ok(lines) or Err(unknown station).
pub fn station(
    root: &Path,
    cfg: Option<&Value>,
    station: &str,
    timeout: Duration,
) -> Result<Vec<Reach>, String> {
    let want = needs(station).ok_or_else(|| {
        format!(
            "unknown station {station}; use one of {}",
            crate::stations::names().join(", ")
        )
    })?;
    let (ad, _) = cfg.map(AdaptersConfig::from_config).unwrap_or_default();
    let mut out = Vec::new();
    for (what, required) in want {
        let r = match what {
            "repo" => {
                if crate::git::toplevel(root).is_none() {
                    Reach {
                        what,
                        required,
                        can: false,
                        detail: format!("repo: {} is not a git repo", root.display()),
                        fix: Some("run from the app repo checkout".into()),
                    }
                } else {
                    let url = crate::git::git_line(root, &["remote", "get-url", "origin"]);
                    if url.is_empty() {
                        Reach { what, required, can: false, detail: "repo: local checkout only, no origin remote to fetch or push branches".into(), fix: Some("git remote add origin <app repo url>".into()) }
                    } else {
                        match git_reachable(root, "origin", timeout) {
                            Ok(n) => Reach {
                                what,
                                required,
                                can: true,
                                detail: format!("repo: origin answers ({n} branch(es))"),
                                fix: None,
                            },
                            Err(e) => Reach {
                                what,
                                required,
                                can: false,
                                detail: format!("repo: origin does not answer: {e}"),
                                fix: Some(
                                    "check the remote URL and this machine's git credentials"
                                        .into(),
                                ),
                            },
                        }
                    }
                }
            }
            "tracker" => slot_reach(what, required, Slot::Tracker, &ad, timeout),
            "queue" => slot_reach(what, required, Slot::Queue, &ad, timeout),
            "signals" => slot_reach(what, required, Slot::Signals, &ad, timeout),
            "preview" => {
                let pat = cfg
                    .and_then(|c| c.pointer("/preview/urlPattern"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if ad.preview.kind == "none" {
                    Reach {
                        what,
                        required,
                        can: false,
                        detail: "preview: none configured".into(),
                        fix: Some(
                            "edit kojo.json: set adapters.preview.kind (for example url-template) and preview.urlPattern to a URL with {pr} or {sha}, then run kojo config"
                                .into(),
                        ),
                    }
                } else if pat.is_empty() || pat.contains(".invalid") {
                    Reach {
                        what,
                        required,
                        can: false,
                        detail: format!(
                            "preview: {} has no real preview.urlPattern",
                            ad.preview.kind
                        ),
                        fix: Some(
                            "set preview.urlPattern to the real preview URL with {pr} or {sha}"
                                .into(),
                        ),
                    }
                } else {
                    let probe = pat.replace("{pr}", "1").replace("{sha}", "0");
                    match reachable(&probe, timeout) {
                        Ok(d) => Reach {
                            what,
                            required,
                            can: true,
                            detail: format!("preview: {} ({d})", ad.preview.kind),
                            fix: None,
                        },
                        Err(e) => Reach {
                            what,
                            required,
                            can: false,
                            detail: format!("preview: {e}"),
                            fix: Some("check preview.urlPattern and the network".into()),
                        },
                    }
                }
            }
            "ci" => {
                let spec = adapters::find(Slot::Vcs, &ad.vcs.kind);
                let paths: Vec<&str> = spec.map(|s| s.ci_paths.to_vec()).unwrap_or_default();
                let present: Vec<&str> = paths
                    .iter()
                    .copied()
                    .filter(|p| root.join(p.trim_end_matches('/')).exists())
                    .collect();
                if paths.is_empty() {
                    Reach { what, required, can: false, detail: format!("ci: vcs {} has no hosted CI", ad.vcs.kind), fix: Some("edit kojo.json: set adapters.vcs.kind to your host (for example github) for hosted checks, or run the gates locally (kojo check)".into()) }
                } else if present.is_empty() {
                    Reach {
                        what,
                        required,
                        can: false,
                        detail: format!("ci: no CI config found ({})", paths.join(", ")),
                        fix: Some(
                            "the owner adds a CI workflow that runs the repo's checks".into(),
                        ),
                    }
                } else {
                    Reach {
                        what,
                        required,
                        can: true,
                        detail: format!("ci: {} ({})", ad.vcs.kind, present.join(", ")),
                        fix: None,
                    }
                }
            }
            _ => continue,
        };
        out.push(r);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_port_parses_urls() {
        assert_eq!(
            host_port("https://t.example.com/x"),
            Some(("t.example.com".into(), 443))
        );
        assert_eq!(
            host_port("http://127.0.0.1:8080/a?b"),
            Some(("127.0.0.1".into(), 8080))
        );
        assert_eq!(
            host_port("https://u:p@h.example.com"),
            Some(("h.example.com".into(), 443))
        );
        assert_eq!(host_port("https:///x"), None);
    }

    #[test]
    fn probes_need_a_real_answer() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            for (i, s) in l.incoming().take(2).enumerate() {
                let mut s = s.unwrap();
                let mut b = [0u8; 64];
                let _ = s.read(&mut b);
                if i == 0 {
                    let _ = s.write_all(
                        b"HTTP/1.0 200 OK

",
                    );
                }
            }
        });
        let u = format!("http://127.0.0.1:{port}/");
        assert!(reachable(&u, Duration::from_secs(2)).is_ok());
        assert!(
            reachable(&u, Duration::from_secs(2)).is_err(),
            "a silent listener is not reachable"
        );
        h.join().unwrap();
        if on_path("curl") {
            assert!(reachable("https://kojo-preflight.invalid/", Duration::from_secs(3)).is_err());
        }
    }

    #[test]
    fn a_station_lists_what_it_can_and_cannot_reach() {
        let d = tempfile::tempdir().unwrap();
        let g = |a: &[&str]| {
            assert!(Command::new("git")
                .args(a)
                .current_dir(d.path())
                .output()
                .unwrap()
                .status
                .success())
        };
        g(&["init", "-q"]);
        let cfg = json!({"adapters": {"tracker": {"kind": "none"}, "preview": {"kind": "none"}, "queue": {"kind": "local"}, "vcs": {"kind": "git"}}});
        let r = station(d.path(), Some(&cfg), "witness", Duration::from_secs(2)).unwrap();
        let by = |w: &str| r.iter().find(|x| x.what == w).unwrap().clone();
        assert!(!by("repo").can && by("repo").detail.contains("no origin"));
        assert!(!by("tracker").can && by("tracker").required);
        assert!(!by("preview").can && by("preview").required);
        assert!(by("queue").can);
        let w = station(d.path(), Some(&cfg), "watch", Duration::from_secs(2)).unwrap();
        assert!(w.iter().any(|x| x.what == "signals" && !x.can));
        assert!(station(d.path(), None, "nobody", Duration::from_secs(1)).is_err());
        for s in crate::stations::names() {
            assert!(needs(s).is_some(), "{s} has a preflight");
        }
    }

    /// Round 12: a URL that looks like an option is a URL, never an option.
    #[test]
    fn round12_a_dash_url_is_not_an_option() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("PWNED");
        let url = format!("--upload-pack=touch {}", marker.display());
        assert!(git_reachable(d.path(), &url, Duration::from_secs(5)).is_err());
        assert!(!marker.exists());
    }
}
