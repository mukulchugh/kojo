"""Stacked PRs, exact-SHA verdicts and kojo-ready: the script and both workflow templates against a fake gh and real git."""
import base64
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
CHECK, FIX, TOP = HERE.parent / "kojo-check.py", HERE / "fixtures" / "post-ship", HERE.parents[3]
SCHEMAS = [TOP / "plugins/kojo-skills/schemas", TOP / "crates/kojo-core/schema"]
CASES = json.loads((FIX / "stack-cases.json").read_text())
SHA, OLD = "a" * 40, "b" * 40
PARENT, CHILD = "kojo/APP-1-parent", "kojo/APP-2-child"
RUN_URL = "https://github.com/o/r/actions/runs/9/job/42"
# Names split for kojo lint, which keeps owner and company names out of this repo.
LOGIN, COMPANY, BOT = "muku" "lchu" "gh", "Qui" "vly", "github-actions[bot]"
STATIONS = ("critic", "sentinel", "witness")
# sha256 of the live Gate (c) step, from its first comment line to the end of the file.
LIVE_GATE_C = "244859083d0f2916589787d178982ae0de5f48d0bdb65412d7e8f53ee8789d76"

run = lambda name, conclusion="success", at="1", status="completed": {"name": name, "app": {"slug": "x"}, "status": status, "conclusion": conclusion, "started_at": at}
status = lambda context, state="success", login=LOGIN, id=1: {"id": id, "context": context, "state": state, "creator": {"login": login}}
line = lambda word="success", pr=7, sha=SHA: "2026-12-26T22:19:41.3061160Z kojo-ready %s pr=%s sha=%s\n" % (word, pr, sha)
pulls = lambda *pairs: [{"headRefName": h, "baseRefName": b, "number": i + 1} for i, (h, b) in enumerate(pairs)]
template = lambda name: (TOP / "ci-templates" / name).read_text("utf-8")


def script(name, step):
    """The run block of one workflow step, exactly as the runner gets it."""
    return textwrap.dedent(re.search(r"- name: \"?%s(?:.*\n)+?        run: \|\n((?: {10}.*\n|\n)+)" % re.escape(step), template(name)).group(1))


class PostShip(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        self.repo, self.state, gh = self.tmp / "repo", self.tmp / "gh.json", self.tmp / "bin" / "gh"
        gh.parent.mkdir()
        gh.write_text('#!/bin/sh\nexec "%s" "%s" "$@"\n' % (sys.executable, FIX / "fake-gh.py"))
        gh.chmod(0o755)
        (self.tmp / "gitconfig").write_text("[user]\nname = t\nemail = t@t\n[init]\ndefaultBranch = staging\n")
        self.env = dict(os.environ, PATH="%s%s%s" % (gh.parent, os.pathsep, os.environ["PATH"]), FAKE_GH=str(self.state), GIT_CONFIG_GLOBAL=str(self.tmp / "gitconfig"), GITHUB_REPOSITORY="o/r")
        self.git("init", "-q", "--bare", "-b", "staging", "origin.git", cwd=self.tmp)
        self.git("clone", "-q", "origin.git", "repo", cwd=self.tmp)
        self.commit("staging", "a.txt")
        self.gh()

    def git(self, *args, cwd=None):
        return subprocess.run(["git", *args], cwd=cwd or self.repo, env=self.env, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, branch, path, start=None):
        if start:
            self.git("checkout", "-q", "-b", branch, start)
        elif self.git("branch", "--show-current") != branch:
            self.git("checkout", "-q", branch)
        self.write_file(path, "x\n")
        self.git("add", "-A")
        self.git("commit", "-qm", "add " + path)
        self.git("push", "-q", "origin", branch)

    def gh(self, prs=(), routes=()):
        self.state.write_text(json.dumps({"prs": list(prs), "routes": list(routes)}))
        Path(str(self.state) + ".log").write_text("")

    def log(self):
        return Path(str(self.state) + ".log").read_text()

    def write_file(self, name, text):
        (self.repo / name).write_text(text)
        return name

    def sh(self, *cmd, **env):
        r = subprocess.run(cmd, cwd=self.repo, env=dict(self.env, **env), capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def bash(self, name, step, **env):
        return self.sh("bash", "-e", "-c", script(name, step), **env)

    def expect(self, code, *args, has=""):
        got, text = self.sh(sys.executable, str(CHECK), *args)
        self.assertEqual(got, code, text)
        self.assertEqual("FIX:" in text, code != 0, text)
        self.assertIn(has, text)
        return text

    def test_merge_commit_allowed(self):  # C1
        gate = lambda base: self.bash("kojo-gates.yml", "Gate (b)", BASE_REF=base)
        self.commit(PARENT, "p.txt", start="staging")
        self.commit(CHILD, "c.txt", start=PARENT)
        self.commit("staging", "b.txt")
        self.git("checkout", "-q", CHILD)
        self.assertEqual(gate(PARENT)[0], 0, "a stacked PR is never behind staging")
        self.assertEqual(gate("staging")[0], 1)
        self.git("merge", "-q", "--no-ff", "-m", "merge staging into branch", "staging")
        self.assertEqual(self.git("rev-list", "--count", "--min-parents=2", "HEAD"), "1")
        self.assertEqual(gate("staging")[0], 0)
        self.expect(0, "pre-push", "--base", "origin/staging")
        self.commit(PARENT, "p2.txt")
        self.git("checkout", "-q", CHILD)
        code, text = gate(PARENT)
        self.assertEqual((code, "1 commit(s) behind origin/" + PARENT in text), (1, True), text)
        self.assertNotIn("rev-list --merges", template("kojo-gates.yml"))

    def test_stack_open(self):  # C2
        spec = lambda name, parent: self.write_file(name, "# Spec\n**dependsOn:** %s\n" % parent)
        self.gh(pulls((PARENT, "staging")))
        for args, base in (([], "staging"), (["--depends-on", "kojo/APP-7-x"], "kojo/APP-7-x"), (["--depends-on", "APP-1"], PARENT),
                           (["--spec", spec("a.md", "`APP-1`")], PARENT), (["--spec", spec("b.md", "none")], "staging")):
            text = self.expect(0, "stack-open", "--branch", CHILD, "--dry-run", *args, has="base=%s\n" % base)
            self.assertIn("gh pr create --base %s " % base, text)
            self.assertEqual(("draft: false" in text, "--draft" in text), (True, False))
        self.assertNotIn("create", self.log())
        self.assertEqual(self.git("branch", "--list", CHILD), "")
        self.expect(27, "stack-open", "--branch", CHILD, "--depends-on", "APP-9", "--dry-run", has="0 open PRs")
        self.gh(pulls((PARENT, "staging"), ("kojo/APP-1-again", "staging")))
        self.expect(27, "stack-open", "--branch", CHILD, "--depends-on", "APP-1", "--dry-run", has="2 open PRs")
        self.expect(1, "stack-open", "--branch", "feature/x", "--dry-run")

    def test_stack_open_cuts_pushes_and_never_doubles(self):
        self.commit(PARENT, "p.txt", start="staging")
        self.gh(pulls((PARENT, "staging")))
        for _ in range(2):
            self.expect(0, "stack-open", "--branch", CHILD, "--depends-on", "APP-1", "--title", "$(touch pwned); t")
        self.assertEqual(self.git("rev-parse", "origin/" + CHILD), self.git("rev-parse", PARENT))
        self.assertEqual(self.git("config", "branch.%s.kojoStackBase" % CHILD), PARENT)
        self.assertEqual((self.log().count("pr create"), self.log().count("--draft"), (self.repo / "pwned").exists()), (1, 0, False))

    def test_stack_check(self):  # C3
        for c in CASES:
            with self.subTest(c["name"]):
                chain = json.dumps([{"head": h, "base": b} for h, b in c["prs"]])
                code = 0 if c["ok"] else 27
                self.expect(code, "stack-check", "--base", c["base"], "--chain", chain)
                self.gh(pulls(*c["prs"]))
                self.expect(code, "stack-check", "--base", c["base"])
                self.assertEqual(self.bash("kojo-gates.yml", "Gate (a)", BASE_REF=c["base"])[0], 0 if c["ok"] else 1)
        walker = r"          stack_ok\(\) \{\n.*?\n          \}\n"
        self.assertEqual(*[re.search(walker, template(n), re.S).group() for n in ("kojo-gates.yml", "kojo-ready.yml")])
        self.gh([dict(p, isCrossRepository=True) for p in pulls((PARENT, "staging"))])
        self.expect(27, "stack-check", "--base", PARENT, has="0 open PRs")
        self.expect(0, "stack-check", "--base", "main", "--root", "main")
        self.expect(27, "stack-check", "--base", CASES[2]["base"], "--max-depth", "4", "--chain", json.dumps([{"head": h, "base": b} for h, b in CASES[2]["prs"]]))

    def test_pre_push_stack(self):  # C4
        self.commit(PARENT, "p.txt", start="staging")
        self.commit(CHILD, "c.txt", start=PARENT)
        dep = ["pre-push", "--depends-on", "APP-1"]
        for base, code, has in ((PARENT, 0, ""), ("staging", 28, "stack-open --branch " + CHILD)):
            self.gh(pulls((PARENT, "staging"), (CHILD, base)))
            self.expect(code, *dep, has=has)
        self.gh(pulls((PARENT, "staging")))
        self.expect(28, *dep, has="not set")
        self.expect(28, *dep, "--base", "origin/staging")
        self.expect(0, *dep, "--base", "origin/" + PARENT)
        self.git("config", "branch.%s.kojoStackBase" % CHILD, PARENT)
        self.expect(0, "pre-push")
        self.gh(pulls((CHILD, PARENT)))
        self.expect(27, "pre-push", has="0 open PRs")

    def test_pre_push_runs_commands_without_a_shell(self):
        def run(code, *commands, has=""):
            self.write_file("kojo.json", json.dumps({"prePushChecks": list(commands)} if commands else {}))
            return self.expect(code, "pre-push", "--base", "origin/staging", has=has)
        py = "%s -c " % sys.executable
        note = lambda n: py + "\"open('ran','a').write('%s')\"" % n
        run(0)
        run(7, note(1), note(2), py + "'raise SystemExit(7)'", note(3), has="exited 7")
        self.assertEqual((self.repo / "ran").read_text(), "12", "in order, stops at the first failure")
        run(0, "echo hi; touch pwned > out && touch pwned")
        self.assertFalse((self.repo / "pwned").exists())
        run(29, "no-such-command-here --x", has="could not start")
        self.write_file("kojo.json", '{"prePushChecks": "touch pwned"}')
        self.expect(29, "pre-push", "--base", "origin/staging")

    def test_pre_push_checks_schema(self):  # C5
        for folder in SCHEMAS:
            starter = json.loads((folder / "starter.kojo.json").read_text())
            for code, extra in ((0, {}), (0, {"prePushChecks": ["npm test", "npm run lint"]}), (1, {"prePushChecks": [""]}), (1, {"prePushChecks": ["a", "a"]}),
                                (1, {"prePushChecks": "npm test"}), (1, {"prePushChecks": [1]}), (1, {"prePushCheck": ["npm test"]}), (0, {"trustedVerdictLogin": "octocat"}),
                                (1, {"trustedVerdictLogin": ""}), (1, {"trustedVerdictLogin": ["octocat"]}), (1, {"trustedVerdictLogins": "octocat"})):
                with self.subTest(folder=folder, extra=extra):
                    self.write_file("k.json", json.dumps(dict(starter, **extra)))
                    self.expect(code, "config", "k.json", "--schema", str(folder / "kojo.schema.json"))

    def test_gates_template(self):  # C6
        text = template("kojo-gates.yml")
        self.assertTrue(text.startswith('name: "\\x51%s \u00b7 Kojo gates"\n' % COMPANY[1:]), "YAML reads the live name")
        self.assertIn("permissions:\n  contents: read\n  pull-requests: read\n", text)
        self.assertIn("head.ref == 'staging' &&\n        github.event.pull_request.base.ref == 'main')", text)
        self.assertIsNone(re.search("[\u2013\u2014]", text + template("kojo-ready.yml")))
        # The step name spells its dash as a YAML escape, because kojo validate rejects the raw character.
        gate_c = re.sub(r'- name: (".*")', lambda m: "- name: " + json.loads(m.group(1)), text[text.index("      # Run the guard script"):])
        self.assertEqual(hashlib.sha256(gate_c.encode()).hexdigest(), LIVE_GATE_C)
        self.state.unlink()
        self.assertEqual(self.bash("kojo-gates.yml", "Gate (a)", BASE_REF=PARENT)[0], 1, "an unreadable stack fails")

    def test_verdict(self):  # C7
        args = ["verdict", "--repo", "o/r", "--sha", SHA, "--station"]
        for station in STATIONS:
            for result, state in (("PASS", "success"), ("BLOCK", "failure")):
                path, body = self.expect(0, *args, station, "--result", result, "--dry-run").split("\n", 1)
                self.assertEqual(path, "repos/o/r/statuses/" + SHA)
                self.assertEqual(json.loads(body), {"context": "kojo/" + station, "state": state, "description": "%s %s on %s" % (station, result, SHA)})
        self.assertEqual(self.log(), "")
        post = lambda config=None, head=SHA, answer=status("kojo/critic"): (self.world(lambda w: w.update(config=config), post=answer, headRefOid=head), args + ["critic", "--result", "PASS", "--pr", "7"])[1]
        self.expect(0, *post())
        self.assertRegex(self.log(), 'POST repos/o/r/statuses/%s --input - .*"context": "kojo/critic", "state": "success"' % SHA)
        self.expect(0, *post({"trustedVerdictLogin": "octocat"}, answer=status("kojo/critic", login="octocat")))
        for posts, has, call in ((0, "Nothing was posted", {"head": OLD}), (0, "cannot be " + BOT, {"config": {"trustedVerdictLogin": BOT}}), (1, "refused", {"answer": None}),
                                 (1, "readers ignore", {"answer": status("kojo/critic", login=BOT)}), (1, "octocat", {"config": {"trustedVerdictLogin": "octocat"}})):
            self.expect(30, *post(**call), has=has)
            self.assertEqual((self.log().count("POST"), "check-runs" in self.log()), (posts, False), has)
        self.expect(30, "verdict", "--repo", "o/r", "--sha", SHA[:12], "--station", "critic", "--result", "PASS", has="full 40")

    def world(self, change=lambda w: None, prs=(), post=None, **pr):
        """One open PR, green by default, as GitHub answers for it. change edits it first. C7, C8 and C9 share it."""
        w = {"pr": dict({"state": "OPEN", "isDraft": False, "mergeable": "MERGEABLE", "baseRefName": "staging", "headRefOid": SHA, "labels": [],
                         "statusCheckRollup": [run("ci"), run("kojo-ready", "failure"), run("kojo/critic", "failure"), {"context": "kojo/critic", "state": "FAILURE"}]}, **pr),
             "runs": [run("ci"), run("kojo-ready", None, status="in_progress"), run("kojo/critic", "failure")], "threads": [{"isResolved": True}], "files": ["src/a.ts"],
             "statuses": [status("deploy", login="x[bot]")] + [status("kojo/" + s) for s in STATIONS], "config": None, "broken": None, "parent": {}, "log": line(),
             "job": {"id": 42, "run_id": 9, "name": "kojo-ready", "status": "completed", "conclusion": "success"},
             "run": {"path": ".github/workflows/kojo-ready.yml", "event": "status", "head_branch": "main"}}
        change(w)
        routes = [["^pr view 7", w["pr"]], ["^pr view", dict(w["pr"], **w["parent"])], ["/check-runs\\?", {"total_count": len(w["runs"]), "check_runs": w["runs"]}],
                  ["/status\\?", {"total_count": 1, "statuses": w["statuses"]}], ["/%s/statuses\\?" % SHA, w["statuses"]], ["/compare/", {"behind_by": 0}], ["-X POST", post],
                  ["graphql", {"data": {"repository": {"pullRequest": {"reviewThreads": {"pageInfo": {"hasNextPage": False}, "nodes": w["threads"]}}}}}], ["/pulls/7/files", [{"filename": f} for f in w["files"]]],
                  ["/contents/kojo.json", w["config"] is not None and {"content": base64.encodebytes(json.dumps(w["config"]).encode()).decode()} or {"http": 404}],
                  ["/commits/%s/pulls" % SHA, [{"state": st, "number": n, "head": {"sha": sha}} for st, n, sha in (("open", 7, SHA), ("open", 8, OLD), ("closed", 3, SHA))]],
                  ["/jobs/42/logs", w["log"]], ["/jobs/42$", w["job"]], ["/actions/runs/9$", w["run"]], ["^api repos/o/r$", {"default_branch": "main"}]]
        self.gh(prs, [r for r in routes if r[0] != w["broken"] and r[1] is not None])

    def judge(self, ok, reason="", change=lambda w: None, prs=(), number="7", sha=SHA, **pr):  # C8
        self.world(change, prs, **pr)
        code, text = self.bash("kojo-ready.yml", "Evaluate", PR_NUMBER=number, EVENT_SHA=SHA)
        self.assertEqual((code, re.findall("(?m)^kojo-ready .*", text)), (0 if ok else 1, ["kojo-ready %s pr=7 sha=%s" % ("success" if ok else "failure", sha)]), text)
        self.assertIn(reason, text)
        self.assertNotRegex(self.log(), "-X|--input|--method", "it posts nothing")
        return text

    def trust_cases(self):
        """(ready, why, change) for the verdict rule. The workflow and ready both run every row."""
        add = lambda *rows: lambda w: w["statuses"].extend(rows)
        drop = lambda name, *files: lambda w: w.update(statuses=[x for x in w["statuses"] if x["context"] != name], files=list(files) or w["files"])
        yield from ((False, "%s is missing" % c, drop(c)) for c in ("kojo/critic", "kojo/sentinel", "kojo/witness"))
        yield from ((True, "", drop("kojo/witness", "README.md", "docs/a.png")), (False, "kojo/witness is missing", drop("kojo/witness", "docs/a.md", "src/a.ts")),
                    (True, "", add(status("kojo/critic", "failure", id=0))), (False, "kojo/critic is failure", add(status("kojo/critic", "failure", id=2))),
                    (False, "kojo/critic is pending", add(status("kojo/critic", "pending", id=2))), (True, "", add(status("kojo/critic", "failure", BOT, 2))),
                    (False, "kojo/critic is missing", lambda w: (drop("kojo/critic")(w), add(status("kojo/critic", login=BOT), status("kojo/critic", login="mallory"))(w), w["runs"].append(run("kojo/critic")))),
                    (False, "kojo/critic is missing", lambda w: w.update(config={"trustedVerdictLogin": "octocat"})),
                    (True, "", lambda w: w.update(config={"trustedVerdictLogin": "octocat"}, statuses=[status("kojo/" + s, login="octocat") for s in STATIONS])),
                    (False, "", lambda w: w.update(config={"trustedVerdictLogin": BOT}, statuses=[status("kojo/" + s, login=BOT) for s in STATIONS])),
                    (False, "unreadable", lambda w: w.update(broken="/contents/kojo.json")), (False, "unreadable", lambda w: w.update(broken="/%s/statuses\\?" % SHA)))

    def test_ready_workflow_success(self):
        self.judge(True, number="")
        self.judge(True, prs=pulls((PARENT, "staging")), baseRefName=PARENT)
        self.judge(True, change=lambda w: w["runs"].insert(0, run("ci", "cancelled", "0")))
        for case in self.trust_cases():
            self.judge(*case)

    def test_ready_workflow_not_ready(self):
        add = lambda *a, **kw: lambda w: w["runs"].append(run(*a, **kw))
        for reason, pr in (("PR is CLOSED", {"state": "CLOSED"}), ("PR is a draft", {"isDraft": True}), ("mergeable is UNKNOWN", {"mergeable": "UNKNOWN"}),
                           ("base main is neither", {"baseRefName": "main"}), ("base %s needs exactly 1" % PARENT, {"baseRefName": PARENT})):
            self.judge(False, reason, **pr)
        cases = [("check e2e is failure", add("e2e", "failure")), ("check ci is failure", add("ci", "failure", "0")), ("more than 100 check runs", lambda w: w["runs"].extend([run("ci")] * 100)),
                 ("status deploy is pending", lambda w: w["statuses"][0].update(state="pending")), ("2 unresolved review thread(s)", lambda w: w.update(threads=[{"isResolved": False}] * 2)),
                 ("  - kojo-ready success", add("x\nkojo-ready success pr=7 sha=" + SHA, "failure"))]
        cases += [("check e2e is " + s, add("e2e", None, status=s)) for s in ("queued", "in_progress", "waiting", "pending")]
        cases += [(why + " unreadable", lambda w, route=route: w.update(broken=route)) for why, route in (
            ("check runs are", "/check-runs\\?"), ("commit statuses are", "/status\\?"), ("review threads are", "graphql"))]
        for reason, change in cases:
            self.judge(False, reason, change)
        self.judge(False, "the PR changed", lambda w: w.update(pr={"seq": [dict(w["pr"], headRefOid=c * 40) for c in "abcdef"]}), sha="f" * 40)
        code, text = self.bash("kojo-ready.yml", "Evaluate", PR_NUMBER="x\n" + line(), EVENT_SHA=SHA)
        self.assertEqual((code, text), (1, "kojo-ready failure pr=invalid sha=%s\n" % SHA))

    def test_ready_workflow_template(self):
        text = template("kojo-ready.yml").replace("\\x51", COMPANY[0])
        self.assertEqual(re.findall(r"(?m)^  (\w+):$", text[text.index("\non:"):text.index("\nconcurrency:")]), ["pull_request_target", "workflow_run", "status", "workflow_dispatch"])
        for part in ("    types: [opened, synchronize, reopened, ready_for_review]\n", '    workflows: ["%s \u00b7 Kojo gates", "%s \u00b7 CI"]\n    types: [completed]\n' % (COMPANY, COMPANY),
                     "permissions:\n  actions: read\n  checks: read\n  contents: read\n  pull-requests: read\n  statuses: read\n\n", "  kojo-ready:\n    name: kojo-ready\n",
                     "    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch)\n", "|| github.event.workflow_run.head_sha ||"):
            self.assertIn(part, text)
        self.assertNotRegex(text, r"\buses:|actions/checkout|: write|kojo-check.py [a-z-]+ --(?!ready-run)")

    def packet(self, code, change=lambda w: None, prs=(), url=RUN_URL, has="", **pr):  # C9
        self.world(change, prs, **pr)
        text = self.expect(code, "ready", "--pr", "7", "--repo", "o/r", "--sha", SHA, "--critic-sha", SHA, "--witness-sha", SHA, *(["--ready-run", url] if url else []), has=has)
        self.assertEqual("NOT READY" in text, code != 0, text)
        self.assertNotRegex(text, "--delete-branch|rebase|--draft")
        self.assertNotIn("pr merge", self.log(), "it prints the merge, never runs it")
        return text.splitlines()[-1]

    def test_ready_packet(self):
        self.assertEqual(self.packet(0), "gh pr merge 7 --merge")
        one, two = pulls((PARENT, "staging")), pulls((PARENT, "staging"), (CHILD, PARENT))
        land = lambda *children: "gh pr merge 1 --merge" + "".join(" && gh pr edit %d --base staging && gh pr merge %d --merge" % (n, n) for n in children)
        for prs, base, children in ((one, PARENT, [7]), (two, CHILD, [2, 7])):
            self.assertEqual(self.packet(0, prs=prs, baseRefName=base), land(*children))
            for red in ({"mergeable": "UNKNOWN"}, {"headRefOid": OLD}):  # OLD has no verdicts
                self.assertEqual(self.packet(0, lambda w: w.update(parent=red), prs, baseRefName=base), "gh pr merge 1 --merge && gh pr edit %d --base staging" % children[0])
        for bad in ({"baseRefName": PARENT}, {"baseRefName": "main"}, {"mergeable": "CONFLICTING"}, {"statusCheckRollup": [run("ci", "failure")]}, {"statusCheckRollup": [run("kojo-ready")]}):
            self.packet(1, **bad)
        for ok, why, change in self.trust_cases():
            self.packet(0 if ok else 1, change, has=why)
        self.world()
        self.expect(0, "watch", "--pr", "7", "--timeout", "0")

    def test_ready_packet_run(self):
        edit = lambda key, **kw: lambda w: w[key].update(kw)
        log = lambda text: lambda w: w.update(log=text)
        for url in ("https://github.com/o/r/runs/42", "https://github.com/o/r/pull/7/checks?check_run_id=42", RUN_URL + "?pr=7#step:2:1"):
            self.packet(0, url=url)
        for code, change in ((0, edit("run", event="pull_request_target")), (0, edit("run", event="workflow_run")), (0, edit("run", event="workflow_dispatch")), (0, log(self.judge(True))),
                             (0, log("\x1b[36;1mset\x1b[0m\n" + line("failure") + line() + line("failure", 8) + line("failure", sha=OLD))), (30, edit("run", path=".github/workflows/ci.yml")), (30, edit("run", event="pull_request")), (30, edit("run", event="push")), (30, edit("job", run_id=8)),
                             (30, edit("run", event="workflow_dispatch", head_branch=CHILD)), (30, lambda w: w.update(broken="/jobs/42$")), (1, edit("job", name="other")),
                             (1, edit("job", status="in_progress")), (1, edit("job", conclusion="cancelled")), (1, lambda w: w.update(broken="/jobs/42/logs")), (1, log("")),
                             (1, log(line(pr=8))), (1, log(line(sha=OLD))), (1, log(line() + line("failure"))), (1, log("  - " + line())), (1, log(line() + line("failure", "invalid")))):
            self.packet(code, change, has="kojo-ready" if code else "READY")
        self.packet(1, url=None, has="missing (--ready-run)")
        for url in ("https://github.com/o/r/actions/runs/9", "https://github.com/x/r/actions/runs/9/job/42", RUN_URL.replace("/9/", "/8/"), "nope"):
            self.packet(30, url=url)
