//! `kojo context compile`, run as the real binary against throwaway git repos.

use kojo_core::adapters::{kinds, Slot, CONTEXT_FILES};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

struct Repo(tempfile::TempDir);

struct Run {
    code: i32,
    out: String,
}

impl Run {
    fn has(&self, code: i32, want: &str) -> &Self {
        assert_eq!(self.code, code, "{}", self.out);
        assert!(self.out.contains(want), "no {want:?} in:\n{}", self.out);
        self
    }
    fn lacks(&self, bad: &str) -> &Self {
        assert!(!self.out.contains(bad), "{bad:?} in:\n{}", self.out);
        self
    }
    fn starting(&self, prefix: &str) -> Vec<&str> {
        self.out.lines().filter(|l| l.starts_with(prefix)).collect()
    }
}

impl Repo {
    /// A repo on `main` holding `files` (see `write`), with branch `work` checked out.
    fn new(files: &[(&str, &str)]) -> Self {
        let r = Repo(tempfile::tempdir().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.put(files);
        r.git(&["checkout", "-q", "-b", "work"]);
        r
    }
    fn dir(&self) -> &Path {
        self.0.path()
    }
    /// Run a program in the repo, away from the real home and git config.
    fn exec(&self, program: &str, args: &[&str]) -> Run {
        let mut c = Command::new(program);
        c.args(args).current_dir(self.dir());
        c.env("HOME", self.dir().join(".git"));
        let o = c.env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        let code = o.status.code().unwrap_or(-1);
        let out = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into();
        Run { code, out }
    }
    fn git(&self, args: &[&str]) -> String {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let r = self.exec("git", &[&who, args].concat());
        r.has(0, "").out.trim().into()
    }
    /// Write `body` to each path in `paths` (split on spaces). `{p}` in it becomes the path, so
    /// the files differ.
    fn write(&self, paths: &str, body: &str) {
        for p in paths.split_whitespace().map(|p| self.dir().join(p)) {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let own = p.strip_prefix(self.dir()).unwrap().to_str().unwrap();
            std::fs::write(&p, body.replace("{p}", own)).unwrap();
        }
    }
    fn put(&self, files: &[(&str, &str)]) {
        files.iter().for_each(|(p, body)| self.write(p, body));
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "c"]);
    }
    fn link(&self, path: &str, to: &str) {
        self.write(path, "");
        std::fs::remove_file(self.dir().join(path)).unwrap();
        symlink(to, self.dir().join(path)).unwrap();
    }
    fn sha(&self, path: &str) -> String {
        self.git(&["rev-parse", &format!("main:{path}")])
    }
    fn kojo(&self, args: &[&str]) -> Run {
        self.exec(env!("CARGO_BIN_EXE_kojo"), args)
    }
    fn compile(&self) -> Run {
        self.kojo(&["context", "compile", "--base", "main"])
    }
}

/// A valid config with no `docs`, and `context` when it is not null.
fn config(context: Value) -> Value {
    let mut c = kojo_core::schema::starter();
    c.as_object_mut().unwrap().remove("docs");
    if !context.is_null() {
        c["context"] = context;
    }
    c
}

fn sources(list: Value) -> String {
    config(json!({ "sources": list })).to_string()
}

#[test]
fn schema_is_pointer_only() {
    let r = Repo::new(&[]);
    let check = |c: &Value| {
        r.write("kojo.json", &c.to_string());
        r.kojo(&["config", "kojo.json"])
    };
    check(&kojo_core::schema::starter()).has(0, "OK");
    check(&config(Value::Null)).has(0, "OK");
    let list = json!([{"path": "docs/a.md"}, {"path": "docs/adr", "required": true}]);
    for version in ["1.0.0", "1.1.0", "2.0.0"] {
        let mut c = config(json!({ "sources": list }));
        c["schemaVersion"] = json!(version);
        if version != "2.0.0" {
            c.as_object_mut().unwrap().remove("adapters");
        }
        check(&c).has(0, "OK");
    }
    for bad in [
        json!({"path": "a.md", "text": "be nice"}),
        json!({"path": "a.md", "id": "x"}),
        json!({"path": "a.md", "required": "yes"}),
        json!({"required": true}),
        json!({"path": "/etc/passwd"}),
        json!({"path": "../a.md"}),
        json!({"path": "docs/../../a.md"}),
    ] {
        check(&config(json!({ "sources": [bad] }))).has(1, "ERROR $.context.sources[0]");
    }
    let inline = config(json!({"sources": [], "text": "be nice"}));
    check(&inline).has(1, "ERROR $.context.text");
}

#[test]
fn discovers_convention_files_without_config() {
    // One file per line of the convention table, in output order.
    let top = ".claude/rules/deep/a.md .cursor/rules/deep/b.mdc .cursorrules .devin/rules/c.md \
        .github/copilot-instructions.md .github/instructions/d.instructions.md \
        .windsurf/rules/e.md AGENTS.md CLAUDE.md";
    let nested = "pkg/api/.cursor/rules/f.mdc pkg/api/AGENTS.override.md";
    let ignored = "vendor/x/AGENTS.md a/node_modules/x/CLAUDE.md third_party/AGENTS.md \
        tests/fixtures/AGENTS.md testdata/AGENTS.md docs/OLD-AGENTS.md";
    let r = Repo::new(&[(top, "{p}"), (nested, "{p}"), (ignored, "{p}")]);
    let mut rows = vec![];
    for (paths, scope) in [(top, "**"), (nested, "pkg/api/**")] {
        for p in paths.split(' ') {
            let sha = r.sha(p);
            let end = format!("discovered scope={scope} required=no");
            rows.push(format!("SOURCE {p} {sha} {end}"));
        }
    }
    let run = r.compile();
    assert_eq!(run.has(0, "OK:").starting("SOURCE"), rows);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn merges_pointers_without_content() {
    let list = json!([{"path": "docs/odd-name.txt", "required": true}, {"path": "./docs/adr/"}, {"path": "CLAUDE.md"}, {"path": "vendor/AGENTS.md"}]);
    let mut cfg = config(json!({ "sources": list }));
    cfg["docs"] = json!({"agentsGuide": "AGENTS.md", "decisionsDir": "docs/adr", "designGuide": null, "qualityFile": "q.md"});
    let files =
        "AGENTS.md CLAUDE.md docs/odd-name.txt docs/adr/1.md q.md sub/CLAUDE.md vendor/AGENTS.md";
    let r = Repo::new(&[("kojo.json", &cfg.to_string()), (files, "SECRET-TEXT {p}")]);
    // Written by hand from the spec: path, then the end of its line.
    let want = [
        ("AGENTS.md", "docs scope=** required=no"),
        ("CLAUDE.md", "pointer scope=** required=no"),
        ("docs/adr", "pointer scope=** required=no"),
        ("docs/odd-name.txt", "pointer scope=** required=yes"),
        ("q.md", "docs scope=** required=no"),
        ("sub/CLAUDE.md", "discovered scope=sub/** required=no"),
        ("vendor/AGENTS.md", "pointer scope=** required=no"),
    ];
    let row = |(p, end): (&str, &str)| format!("SOURCE {p} {} {end}", r.sha(p));
    let lines = want.map(row);
    let hashed = want.map(|(p, _)| format!("{p} {}\n", r.sha(p))).concat();
    r.write(".git/hashed", &hashed);
    let sum = r.exec("sha256sum", &[".git/hashed"]).out;
    let digest = format!("sha256:{}", &sum[..64]);

    let text = r.compile();
    text.has(0, "OK:").lacks("SECRET-TEXT");
    assert_eq!(text.starting("SOURCE"), lines);
    assert_eq!(text.starting("DIGEST"), [format!("DIGEST {digest}")]);
    assert_eq!(text.starting("DEPRECATED docs").len(), 1);

    let run = r.kojo(&["context", "compile", "--base", "main", "--json"]);
    run.has(0, "sources").lacks("SECRET-TEXT");
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!((&v["ok"], &v["code"]), (&json!(true), &json!(0)));
    assert_eq!(v["mergeBase"], json!(r.git(&["rev-parse", "main"])));
    assert_eq!(v["digest"], json!(digest));
    assert_eq!(v["sources"].as_array().unwrap().len(), want.len());
    let odd = json!({"path": "docs/odd-name.txt", "sha": r.sha("docs/odd-name.txt"), "origin": "pointer", "scope": "**", "required": true});
    assert_eq!(v["sources"][3], odd);
    assert_eq!(v["fixes"], json!([]));
    assert!(v["lines"].is_array());
}

#[test]
fn compiles_from_merge_base_only() {
    let list = |p: &str| sources(json!([{ "path": p }]));
    let files = ("rules.md AGENTS.md", "v1 {p}");
    let r = Repo::new(&[("kojo.json", &list("rules.md")), files]);
    let before = r.compile();
    before.has(0, "OK:");
    let same = |what: &str| {
        let now = r.compile();
        now.has(0, "OK:");
        for p in ["SOURCE", "DIGEST"] {
            assert_eq!(now.starting(p), before.starting(p), "{what}");
        }
    };
    r.write("rules.md AGENTS.md sub/CLAUDE.md extra.md", "v2");
    r.write("kojo.json", &list("extra.md"));
    same("uncommitted");
    r.put(&[]);
    same("committed");
    r.write("kojo.json", "{ broken");
    same("broken only in the working tree");
}

#[test]
fn refuses_links_that_leave_the_repo() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.md"), "OUTSIDE-MARKER").unwrap();
    let absolute = outside.path().join("secret.md");
    let climbs = format!("{}{}", "../".repeat(30), absolute.display());
    let r = Repo::new(&[("real/guide.md CLAUDE.md", "hello {p}")]);
    let bad = [
        ("a/AGENTS.md", absolute.to_str().unwrap()),
        ("b/AGENTS.md", climbs.as_str()),
        ("c/AGENTS.md", "nowhere.md"),
        ("d/AGENTS.md", "../e/AGENTS.md"),
        ("e/AGENTS.md", "../d/AGENTS.md"),
        ("f/AGENTS.md", "../real"),
        ("g/AGENTS.md", "../folder-link/guide.md"),
    ];
    bad.iter().for_each(|(p, to)| r.link(p, to));
    r.link("folder-link", "real");
    r.link("ok/AGENTS.md", "../real/guide.md");
    // hops/8.md is 8 links away from the file, hops/9.md is 9.
    r.link("hops/1.md", "../real/guide.md");
    for n in 2..=9 {
        r.link(&format!("hops/{n}.md"), &format!("{}.md", n - 1));
    }
    r.put(&[]);
    r.git(&["branch", "-q", "-f", "main", "work"]);

    let run = r.compile();
    run.has(0, "OK:").lacks("OUTSIDE-MARKER");
    let guide = r.sha("real/guide.md");
    run.has(0, &format!("SOURCE real/guide.md {guide} discovered scope=ok/** required=no aliases=ok/AGENTS.md\n"));
    assert_eq!(run.starting("SOURCE").len(), 2, "{}", run.out);
    for (p, _) in bad {
        run.has(0, &format!("WARN context-link {p}"));
    }

    let more = ["folder-link", "ok/AGENTS.md", "hops/8.md", "hops/9.md"];
    let all = bad.iter().map(|(p, _)| *p).chain(more);
    let list: Vec<Value> = all.map(|p| json!({ "path": p })).collect();
    r.put(&[("kojo.json", &sources(json!(list)))]);
    let run = r.compile();
    run.has(1, "FAIL:").lacks("OUTSIDE-MARKER");
    for (p, _) in bad {
        run.has(1, &format!("ERROR context-pointers {p}"));
    }
    run.has(1, "ERROR context-pointers folder-link")
        .has(1, "ERROR context-pointers hops/9.md")
        .lacks("context-pointers ok/")
        .lacks("context-pointers hops/8.md");

    #[cfg(unix)]
    {
        let pipe = outside.path().join("pipe");
        r.exec("mkfifo", &[pipe.to_str().unwrap()]).has(0, "");
        r.link("kojo.json", pipe.to_str().unwrap());
        r.put(&[]);
        r.compile().has(3, "CONTEXT unknown").lacks("OK");
    }
}

#[test]
fn fails_on_missing_pointer() {
    let r = Repo::new(&[("AGENTS.md", "hi")]);
    let mut docs = config(Value::Null);
    docs["docs"] = json!({"agentsGuide": "AGENTS.md", "decisionsDir": "docs/typo"});
    for (cfg, path) in [
        (sources(json!([{"path": "docs/typo.md"}])), "docs/typo.md"),
        (docs.to_string(), "docs/typo"),
    ] {
        r.put(&[("kojo.json", &cfg)]);
        // On disk but not committed is still missing.
        r.write("docs/typo.md", "not committed");
        let run = r.compile();
        run.has(1, &format!("ERROR context-pointers {path}"));
        assert_eq!(run.starting("FIX:").len(), 1, "{}", run.out);
        run.has(1, "FAIL:").lacks("OK:");
        std::fs::remove_dir_all(r.dir().join("docs")).unwrap();
    }
}

#[test]
fn fails_on_dropped_required_doc() {
    let list = json!([{"path": "rules.md", "required": true}, {"path": "adr", "required": true}, {"path": "note.md"}]);
    let files = "rules.md adr/1.md adr/2.md note.md AGENTS.md other.md";
    let r = Repo::new(&[("kojo.json", &sources(list.clone())), (files, "text")]);
    r.compile().has(0, "OK:");
    let without = sources(json!([list[1], list[2]]));
    let softened = sources(json!([{"path": "rules.md"}, list[1], list[2]]));
    // Files removed, files written, blank or edited text, then the dropped path ("" when it passes).
    let cases = [
        ("rules.md", "", "", "rules.md"),
        ("rules.md", "moved.md", "text", "rules.md"),
        ("", "rules.md", " \n\t\n", "rules.md"),
        ("adr/1.md adr/2.md", "", "", "adr"),
        ("", "adr/1.md adr/2.md", "\n", "adr"),
        ("", "kojo.json", &without, "rules.md"),
        ("", "kojo.json", &softened, "rules.md"),
        ("kojo.json", "", "", "rules.md"),
        ("AGENTS.md other.md adr/1.md", "rules.md", "reworded", ""),
    ];
    for (removed, written, body, dropped) in cases {
        r.git(&["reset", "-q", "--hard", "main"]);
        for p in removed.split_whitespace() {
            std::fs::remove_file(r.dir().join(p)).unwrap();
        }
        r.put(&[(written, body)]);
        let run = r.compile();
        let want = format!("ERROR context-required {dropped}:");
        match dropped {
            "" => run.has(0, "OK:"),
            _ => run.has(1, &want).lacks("OK:"),
        };
    }
}

#[test]
fn unknown_is_never_a_pass() {
    let unknown = |run: Run| {
        run.has(3, "CONTEXT unknown").has(3, "FIX: ").lacks("OK");
    };
    let r = Repo::new(&[("AGENTS.md", "hi")]);
    unknown(r.kojo(&["context", "compile"]));
    unknown(r.kojo(&["context", "compile", "--base", "nope"]));
    unknown(r.kojo(&["context", "compile", "--base=--octopus"]));
    let run = r.kojo(&["context", "compile", "--json"]);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!((&v["ok"], &v["code"]), (&json!(false), &json!(3)));
    assert_eq!((&v["digest"], &v["sources"]), (&Value::Null, &json!([])));

    let inline = sources(json!([{"path": "AGENTS.md", "text": "be nice"}]));
    let good = sources(json!([{"path": "gone.md", "required": true}]));
    for bad in ["{ nope", "[]", "", &inline] {
        // Bad at HEAD, good (and dropping a required doc) at the base: 3 beats 1.
        let r = Repo::new(&[("kojo.json", &good), ("gone.md", "x")]);
        std::fs::remove_file(r.dir().join("gone.md")).unwrap();
        r.put(&[("kojo.json", bad)]);
        unknown(r.compile());
        // Bad at the base, fixed at HEAD.
        let r = Repo::new(&[("kojo.json", bad)]);
        r.put(&[("kojo.json", &sources(json!([])))]);
        unknown(r.compile());
    }
}

#[test]
fn schema_accepts_tracks_paths() {
    let r = Repo::new(&[]);
    let check = |tracks: Value| {
        r.write(
            "kojo.json",
            &sources(json!([{"path": "a.md", "tracksPaths": tracks}])),
        );
        r.kojo(&["config", "kojo.json"])
    };
    for good in [json!([]), json!(["src/**/*.{rs,ts}", "docs/", "a[bc]?.md"])] {
        check(good).has(0, "OK");
    }
    let at = "ERROR $.context.sources[0].tracksPaths";
    for bad in [
        "src/{a", "src/[a", "src/**x", "a//b", "!src", "/etc", "../x", "",
    ] {
        check(json!(["src/**", bad])).has(1, &format!("{at}[1]"));
    }
    check(json!("src/**")).has(1, at);
    check(json!([1])).has(1, at);
}

#[test]
fn collapses_aliases() {
    let list =
        json!([{"path": "link.md", "required": true}, {"path": "docs/one.md"}, {"path": "docs"}]);
    let r = Repo::new(&[
        ("kojo.json", &sources(list)),
        ("docs/one.md docs/two.md docs/three.md", "{p}"),
        // A copy, and stubs of a file, of a link and of a stub.
        ("b/AGENTS.md c/AGENTS.md", "same"),
        ("a/CLAUDE.md", "\n  @../docs/one.md\n\n"),
        ("d/CLAUDE.md", "@../link.md"),
        ("e/CLAUDE.md", "@../f/CLAUDE.md"),
        ("f/CLAUDE.md", "@../docs/three.md"),
        // Never an alias, even with equal text.
        (
            "g/CLAUDE.md h/CLAUDE.md",
            "@../docs/one.md\n@../docs/two.md",
        ),
        ("i/CLAUDE.md j/CLAUDE.md", "@../../out.md"),
        ("k/CLAUDE.md", "@/etc/passwd"),
        ("l/CLAUDE.md", "@CLAUDE.md"),
        ("m/CLAUDE.md", "@../docs"),
        ("n/CLAUDE.md", "@../docs/one.md is the guide"),
        ("o/CLAUDE.md", "@../dir-link/one.md"),
    ]);
    r.link("link.md", "docs/two.md");
    r.link("dir-link", "docs");
    r.put(&[]);
    r.git(&["branch", "-q", "-f", "main", "work"]);

    let row = |path: &str, end: &str| format!("SOURCE {path} {} {end}", r.sha(path));
    let mut want = vec![
        row(
            "b/AGENTS.md",
            "discovered scope=b/**,c/** required=no aliases=c/AGENTS.md",
        ),
        row("docs", "pointer scope=** required=no"),
        row(
            "docs/one.md",
            "pointer scope=** required=no aliases=a/CLAUDE.md",
        ),
        row(
            "docs/three.md",
            "discovered scope=e/**,f/** required=no aliases=e/CLAUDE.md,f/CLAUDE.md",
        ),
        row(
            "docs/two.md",
            "pointer scope=** required=yes aliases=d/CLAUDE.md,link.md",
        ),
    ];
    for d in ["g", "h", "i", "j", "k", "l", "m", "n", "o"] {
        let end = format!("discovered scope={d}/** required=no");
        want.push(row(&format!("{d}/CLAUDE.md"), &end));
    }
    let run = r.compile();
    run.has(0, "OK:").lacks("WARN");
    assert_eq!(run.starting("SOURCE"), want);

    // The digest covers the rows that are left.
    let cut = |l: &String| l.split(' ').skip(1).take(2).collect::<Vec<_>>().join(" ") + "\n";
    r.write(".git/hashed", &want.iter().map(cut).collect::<String>());
    let sum = r.exec("sha256sum", &[".git/hashed"]).out;
    run.has(0, &format!("DIGEST sha256:{}", &sum[..64]));

    let run = r.kojo(&["context", "compile", "--base", "main", "--json"]);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!(
        v["sources"][4]["aliases"],
        json!(["d/CLAUDE.md", "link.md"])
    );
    assert_eq!(v["sources"][1].get("aliases"), None);
}

#[test]
fn fails_on_dangling_required_stub() {
    let list = json!([{"path": "stub.md", "required": true}]);
    let r = Repo::new(&[
        ("kojo.json", &sources(list)),
        ("stub.md", "@a.md\n@b.md"),
        ("a.md b.md", "{p}"),
    ]);
    r.compile().has(0, "OK:");
    std::fs::remove_file(r.dir().join("a.md")).unwrap();
    r.put(&[]);
    r.compile().has(0, "OK:");
    std::fs::remove_file(r.dir().join("b.md")).unwrap();
    r.put(&[]);
    // On disk but not committed does not count.
    r.write("b.md", "not committed");
    let run = r.compile();
    run.has(1, "ERROR context-required stub.md:").lacks("OK:");
    assert_eq!(run.starting("FIX:").len(), 1, "{}", run.out);
    r.git(&["clean", "-q", "-f"]);
    for body in ["@../out.md", "@/etc/passwd"] {
        r.put(&[("stub.md", body)]);
        r.compile().has(1, "ERROR context-required stub.md:");
    }
    // One import that ends at a file is enough, and so is text of its own.
    for body in ["@gone.md\n@kojo.json", "@gone.md\nBe kind."] {
        r.put(&[("stub.md", body)]);
        r.compile().has(0, "OK:");
    }
}

#[test]
fn warns_on_stale_source() {
    let track = |p: &str| json!({"path": p, "tracksPaths": ["src/**/*.{rs,ts}"]});
    let docs = ["api.md", "link.md", "adr", "stub.md"];
    let r = Repo::new(&[
        ("kojo.json", &sources(json!(docs.map(track)))),
        (
            "api.md real.md imported.md adr/1.md src/a.rs src/a.txt",
            "{p}",
        ),
        ("stub.md", "@imported.md"),
    ]);
    r.link("link.md", "real.md");
    r.put(&[]);
    r.git(&["branch", "-q", "-f", "main", "work"]);
    // Files changed on the branch, then the docs left stale.
    let cases = [
        ("", ""),
        ("src/a.txt", ""),
        ("api.md", ""),
        ("src/a.rs", "adr api.md link.md stub.md"),
        ("src/new/b.ts api.md", "adr link.md stub.md"),
        ("src/a.rs api.md real.md adr/2.md imported.md", ""),
        ("src/a.rs api.md link.md adr/1.md stub.md", ""),
        // The pointers of the merge-base decide.
        ("src/a.rs kojo.json", "adr api.md link.md stub.md"),
    ];
    for (changed, stale) in cases {
        r.git(&["reset", "-q", "--hard", "main"]);
        if changed.contains("link.md") {
            std::fs::remove_file(r.dir().join("link.md")).unwrap();
        }
        let unlisted = sources(json!([]));
        r.put(&[(
            changed,
            if changed.contains("json") {
                &unlisted
            } else {
                "new"
            },
        )]);
        // Not committed, so not a change.
        r.write("api.md src/a.rs", "dirty");
        let run = r.compile();
        run.has(0, "OK:");
        let warned: Vec<&str> = run.starting("WARN context-stale ");
        let paths: Vec<&str> = warned
            .iter()
            .map(|l| l.split([' ', ':']).nth(2).unwrap())
            .collect();
        assert_eq!(paths.join(" "), stale, "{changed}\n{}", run.out);
        assert_eq!(run.starting("FIX:").len(), paths.len(), "{}", run.out);
    }
}

#[test]
fn warns_on_duplicate_paragraphs() {
    let long = "\u{e9}".repeat(99) + " " + &"b".repeat(100);
    let short = "c".repeat(199);
    let list = json!([{"path": "x.md"}, {"path": "y.md"}, {"path": "copy.md"}, {"path": "docs"}]);
    let r = Repo::new(&[("x.md y.md", "{p}")]);
    // Only HEAD has the pointers and the paragraphs. y.md wraps it another way.
    let wrapped = format!(
        "# y\r\n \t\r\n  {}\r\n\r\n{short}",
        long.replace(' ', "\r\n\t")
    );
    r.put(&[
        ("kojo.json", &sources(list)),
        (
            "x.md copy.md docs/z.md unlisted.md",
            &format!("{long}\n\n{short}\n\n{long}\n"),
        ),
        ("y.md", &wrapped),
        ("CLAUDE.md", "@x.md"),
    ]);
    r.write("AGENTS.md", &long);
    let run = r.compile();
    run.has(0, "OK:").lacks("\u{e9}").lacks("bbb").lacks("ccc");
    let warned = run.starting("WARN");
    assert_eq!(warned.len(), 1, "{}", run.out);
    assert!(
        warned[0].starts_with("WARN context-dupes copy.md: "),
        "{}",
        run.out
    );
    assert!(warned[0].ends_with(" y.md"), "{}", run.out);
    assert_eq!(run.starting("FIX:").len(), 1);

    let run = r.kojo(&["context", "compile", "--base", "main", "--json"]);
    let v: Value = serde_json::from_str(&run.out).unwrap();
    assert_eq!((&v["ok"], &v["code"]), (&json!(true), &json!(0)));
    assert!(v["lines"]
        .to_string()
        .contains("WARN context-dupes copy.md"));
    assert_eq!(v["fixes"].as_array().unwrap().len(), 1);

    std::fs::remove_file(r.dir().join("AGENTS.md")).unwrap();
    r.put(&[("y.md", &format!("{long}!"))]);
    r.compile().has(0, "OK:").lacks("WARN");
}

#[test]
fn bounds_duplicate_warnings() {
    let long = "b".repeat(200);
    let many: Vec<String> = (0..120).map(|n| format!("d{n}/AGENTS.md")).collect();
    let r = Repo::new(&[]);
    r.put(&[(&many.join(" "), &format!("{{p}}\n\n{long}"))]);
    let run = r.compile();
    run.has(0, "OK:").lacks("bbb");
    // 120 files make 7140 pairs.
    let warned = run.starting("WARN context-dupes ");
    assert_eq!(warned.len(), 100);
    assert_eq!(warned.iter().collect::<BTreeSet<_>>().len(), 100);
    assert_eq!(run.starting("FIX:").len(), 100);
}

#[test]
fn skips_huge_files_when_looking_for_duplicates() {
    let long = "b".repeat(200);
    let limit = 5 * 1024 * 1024;
    let r = Repo::new(&[]);
    for (size, warnings) in [(limit, 1), (limit + 1, 0)] {
        let mut big = format!("{long}\n\n");
        big += &"x\n\n".repeat((size - big.len()) / 3);
        big += &"y".repeat(size - big.len());
        r.put(&[("a/AGENTS.md", &big), ("b/AGENTS.md", &long)]);
        let run = r.compile();
        run.has(0, "OK:");
        assert_eq!(run.starting("WARN context-dupes ").len(), warnings);
    }
}

#[test]
fn core_has_no_runtime_specific_text() {
    let src = include_str!("../../kojo-core/src/context.rs").to_lowercase();
    for p in CONTEXT_FILES.iter().map(|p| p.trim_start_matches("**/")) {
        assert!(!src.contains(&p.to_lowercase()), "context.rs names {p}");
    }
    for k in kinds(Slot::Runtime) {
        let allowed = k.len() < 4 || ["manual", "custom"].contains(&k);
        assert!(allowed || !src.contains(k), "context.rs names {k}");
    }
}
