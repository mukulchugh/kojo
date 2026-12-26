"""Stacked PRs, exact-SHA verdicts and kojo-ready: the script and both workflow templates against a fake gh and real git."""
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

HERE = os.path.dirname(os.path.abspath(__file__))
CHECK = os.path.join(HERE, "..", "kojo-check.py")
FIX = os.path.join(HERE, "fixtures", "post-ship")
TOP = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
SCHEMAS = [os.path.join(TOP, "plugins", "kojo-skills", "schemas"), os.path.join(TOP, "crates", "kojo-core", "schema")]
with open(os.path.join(FIX, "stack-cases.json")) as cases:
    CASES = json.load(cases)
SHA, OLD = "a" * 40, "b" * 40
PARENT, CHILD = "kojo/APP-1-parent", "kojo/APP-2-child"
RUN_URL = "https://github.com/o/r/runs/42"
# sha256 of the live Gate (c) step, from its first comment line to the end of the file.
LIVE_GATE_C = "244859083d0f2916589787d178982ae0de5f48d0bdb65412d7e8f53ee8789d76"


def template(name):
    with open(os.path.join(TOP, "ci-templates", name), encoding="utf-8") as f:
        return f.read()


def script(name, step):
    """The run block of one workflow step, exactly as the runner gets it."""
    m = re.search(r"- name: \"?%s(?:.*\n)+?        run: \|\n((?: {10}.*\n|\n)+)" % re.escape(step), template(name))
    return textwrap.dedent(m.group(1))


def pulls(*pairs):
    return [{"headRefName": h, "baseRefName": b, "number": i + 1} for i, (h, b) in enumerate(pairs)]


class PostShip(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp)
        self.repo, self.state = os.path.join(self.tmp, "repo"), os.path.join(self.tmp, "gh.json")
        os.mkdir(os.path.join(self.tmp, "bin"))
        gh = os.path.join(self.tmp, "bin", "gh")
        with open(gh, "w") as f:
            f.write('#!/bin/sh\nexec "%s" "%s" "$@"\n' % (sys.executable, os.path.join(FIX, "fake-gh.py")))
        os.chmod(gh, 0o755)
        self.env = dict(os.environ, PATH=os.path.join(self.tmp, "bin") + os.pathsep + os.environ["PATH"], FAKE_GH=self.state,
                        GIT_CONFIG_GLOBAL=os.devnull, GITHUB_REPOSITORY="o/r")
        self.git("init", "-q", "--bare", "-b", "staging", "origin.git", cwd=self.tmp)
        self.git("init", "-q", "-b", "staging", "repo", cwd=self.tmp)
        for args in (["config", "user.email", "t@t"], ["config", "user.name", "t"], ["remote", "add", "origin", "../origin.git"]):
            self.git(*args)
        self.commit("staging", "a.txt")
        self.gh()

    def git(self, *args, cwd=None):
        return subprocess.run(["git", *args], cwd=cwd or self.repo, env=self.env, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, branch, path, text="x\n", start=None):
        if start:
            self.git("checkout", "-q", "-b", branch, start)
        elif self.git("branch", "--show-current") != branch:
            self.git("checkout", "-q", branch)
        with open(os.path.join(self.repo, path), "w") as f:
            f.write(text)
        self.git("add", "-A")
        self.git("commit", "-qm", "add " + path)
        self.git("push", "-q", "origin", branch)

    def gh(self, prs=(), routes=()):
        with open(self.state, "w") as f:
            json.dump({"prs": list(prs), "routes": list(routes)}, f)
        open(self.state + ".log", "w").close()

    def log(self):
        with open(self.state + ".log") as f:
            return f.read()

    def run_check(self, *args):
        r = subprocess.run([sys.executable, CHECK, *args], cwd=self.repo, env=self.env, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def expect(self, code, *args, has=""):
        got, text = self.run_check(*args)
        self.assertEqual(got, code, text)
        self.assertEqual("FIX:" in text, code != 0, text)
        self.assertIn(has, text)
        return text

    def bash(self, name, step, **env):
        r = subprocess.run(["bash", "-e", "-c", script(name, step)], cwd=self.repo, env=dict(self.env, **env), capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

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
            self.assertIn("draft: false", text)
            self.assertNotIn("--draft", text)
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
        self.assertEqual(self.log().count("pr create"), 1)
        self.assertNotIn("--draft", self.log())
        self.assertFalse(os.path.exists(os.path.join(self.repo, "pwned")))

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

    def write_file(self, name, text):  # C4
        with open(os.path.join(self.repo, name), "w") as f:
            f.write(text)
        return name

    def test_pre_push_stack(self):
        self.commit(PARENT, "p.txt", start="staging")
        self.commit(CHILD, "c.txt", start=PARENT)
        dep = ["pre-push", "--depends-on", "APP-1"]
        self.gh(pulls((PARENT, "staging"), (CHILD, PARENT)))
        self.expect(0, *dep)
        self.gh(pulls((PARENT, "staging"), (CHILD, "staging")))
        self.assertIn("stack-open", re.search("FIX:.*", self.expect(28, *dep)).group())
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
        with open(os.path.join(self.repo, "ran")) as f:
            self.assertEqual(f.read(), "12", "in order, stops at the first failure")
        run(0, "echo hi; touch pwned > out && touch pwned")
        self.assertFalse(os.path.exists(os.path.join(self.repo, "pwned")))
        run(29, "no-such-command-here --x", has="could not start")
        self.write_file("kojo.json", '{"prePushChecks": "touch pwned"}')
        self.expect(29, "pre-push", "--base", "origin/staging")

    def test_pre_push_checks_schema(self):  # C5
        for folder in SCHEMAS:
            with open(os.path.join(folder, "starter.kojo.json")) as f:
                starter = json.load(f)
            for code, extra in ((0, {}), (0, {"prePushChecks": ["npm test", "npm run lint"]}), (1, {"prePushChecks": [""]}), (1, {"prePushChecks": ["a", "a"]}),
                                (1, {"prePushChecks": "npm test"}), (1, {"prePushChecks": [1]}), (1, {"prePushCheck": ["npm test"]})):
                with self.subTest(folder=folder, extra=extra):
                    self.write_file("k.json", json.dumps(dict(starter, **extra)))
                    self.expect(code, "config", "k.json", "--schema", os.path.join(folder, "kojo.schema.json"))

    def test_gates_template(self):  # C6
        text = template("kojo-gates.yml")
        self.assertIn("permissions:\n  contents: read\n  pull-requests: read\n", text)
        self.assertIn("head.ref == 'staging' &&\n        github.event.pull_request.base.ref == 'main')", text)
        self.assertIsNone(re.search("[\u2013\u2014]", text + template("kojo-ready.yml")))
        # The step name spells its dash as a YAML escape, because kojo validate rejects the raw character.
        gate_c = re.sub(r'- name: (".*")', lambda m: "- name: " + json.loads(m.group(1)), text[text.index("      # Run the guard script"):])
        self.assertEqual(hashlib.sha256(gate_c.encode()).hexdigest(), LIVE_GATE_C)
        os.remove(self.state)
        self.assertEqual(self.bash("kojo-gates.yml", "Gate (a)", BASE_REF=PARENT)[0], 1, "an unreadable stack fails")

    def test_verdict(self):  # C7
        args = ["verdict", "--repo", "o/r", "--sha", SHA, "--station"]
        for station in ("critic", "sentinel", "witness"):
            for result, conclusion in (("PASS", "success"), ("BLOCK", "failure")):
                body = json.loads(self.expect(0, *args, station, "--result", result, "--dry-run"))
                self.assertEqual([body[k] for k in ("name", "head_sha", "status", "conclusion")], ["kojo/" + station, SHA, "completed", conclusion])
        self.assertEqual(self.log(), "")
        head, post = ["pr view 7", {"headRefOid": SHA}], ["-X POST repos/o/r/check-runs", {"html_url": RUN_URL}]
        self.gh(routes=[head, post])
        self.expect(0, *args, "critic", "--result", "PASS", "--pr", "7", has=RUN_URL)
        self.assertIn('"name": "kojo/critic", "head_sha": "%s"' % SHA, self.log())
        self.gh(routes=[["pr view 7", {"headRefOid": OLD}], post])
        self.expect(30, *args, "critic", "--result", "PASS", "--pr", "7", has="Nothing was posted")
        self.assertNotIn("POST", self.log())
        self.gh(routes=[head])
        self.expect(30, *args, "critic", "--result", "PASS", "--pr", "7")
        self.assertEqual((self.log().count("POST"), "statuses" in self.log()), (1, False), "refused once, no commit status fallback")

    def world(self, change=lambda w: None, prs=()):  # C8
        run = lambda name, conclusion="success", at="1", status="completed": {"id": 1, "name": name, "app": {"slug": "x"}, "status": status, "conclusion": conclusion, "started_at": at}
        w = {"pr": {"state": "OPEN", "isDraft": False, "mergeable": "MERGEABLE", "baseRefName": "staging", "headRefOid": SHA}, "run": run,
             "runs": [run("ci"), run("kojo/critic"), run("kojo/sentinel"), run("kojo/witness"), run("kojo-ready", "failure"), run("kojo-ready-eval", None, status="in_progress")],
             "statuses": [{"context": "deploy", "state": "success"}], "threads": [{"isResolved": True}], "files": [{"filename": "src/a.ts"}], "own": []}
        change(w)
        threads = {"pageInfo": {"hasNextPage": False}, "nodes": w["threads"]}
        routes = [["^pr view 7", w["pr"]], ["check_name=kojo-ready", {"check_runs": w["own"]}], ["/check-runs\\?", {"total_count": len(w["runs"]), "check_runs": w["runs"]}],
                  ["/status\\?", {"total_count": 1, "statuses": w["statuses"]}], ["graphql", {"data": {"repository": {"pullRequest": {"reviewThreads": threads}}}}],
                  ["/pulls/7/files", w["files"]], ["/commits/%s/pulls" % SHA, [{"state": "open", "number": 7}, {"state": "closed", "number": 3}]], ["-X (POST|PATCH)", {"html_url": RUN_URL}]]
        self.gh(prs, [r for r in routes if r[0] != w.get("broken")])
        code, text = self.bash("kojo-ready.yml", "Evaluate", PR_NUMBER=w.get("number", ""), EVENT_SHA=SHA)
        self.assertEqual(code, 0, text)
        return re.findall(r"-X (?:POST|PATCH) .*", self.log()), text

    def test_ready_workflow_success(self):
        docs = lambda w: (w["runs"].pop(3), w.update(files=[{"filename": "README.md"}, {"filename": "docs/a.png"}]))
        for name, change, prs in (("all green", lambda w: None, ()), ("docs only needs no witness", docs, ()),
                                  ("stacked", lambda w: w["pr"].update(baseRefName=PARENT), pulls((PARENT, "staging"))),
                                  ("old cancelled run", lambda w: w["runs"].insert(0, w["run"]("ci", "cancelled", "0")), ()),
                                  ("a new PASS replaces a BLOCK", lambda w: w["runs"].append(w["run"]("kojo/critic", "failure", "0")), ())):
            with self.subTest(name):
                posts, text = self.world(change, prs)
                self.assertEqual(len(posts), 1)
                self.assertIn("-X POST repos/o/r/check-runs -f name=kojo-ready -f head_sha=%s -f status=completed -f conclusion=success" % SHA, posts[0], text)
        posts, _ = self.world(lambda w: w["own"].append({"id": 5, "app": {"slug": "github-actions"}}))
        self.assertIn("-X PATCH repos/o/r/check-runs/5 ", posts[0], "the existing kojo-ready is updated")

    def test_ready_workflow_not_ready(self):
        pr = lambda **kw: lambda w: w["pr"].update(kw)
        drop = lambda name: lambda w: w.update(runs=[r for r in w["runs"] if r["name"] != name])
        add = lambda *a, **kw: lambda w: w["runs"].append(w["run"](*a, **kw))
        cases = [("PR is CLOSED", pr(state="CLOSED")), ("PR is a draft", pr(isDraft=True)), ("mergeable is UNKNOWN", pr(mergeable="UNKNOWN")),
                 ("base main is neither", pr(baseRefName="main")), ("base %s needs exactly 1" % PARENT, pr(baseRefName=PARENT)),
                 ("check e2e is failure", add("e2e", "failure")), ("check ci is failure", add("ci", "failure", "0")), ("check kojo/critic is failure", add("kojo/critic", "failure", "2")),
                 ("status deploy is pending", lambda w: w.update(statuses=[{"context": "deploy", "state": "pending"}])),
                 ("2 unresolved review thread(s)", lambda w: w.update(threads=[{"isResolved": False}] * 2)),
                 ("kojo/witness is not a success", lambda w: (drop("kojo/witness")(w), w["files"].append({"filename": "docs/a.md"}))),
                 ("more than 100 check runs", lambda w: w["runs"].extend([w["run"]("ci")] * 100))]
        cases += [("check e2e is " + s, add("e2e", None, status=s)) for s in ("queued", "in_progress", "waiting", "pending")]
        cases += [("%s is not a success" % s, drop(s)) for s in ("kojo/critic", "kojo/sentinel", "kojo/witness")]
        cases += [(why + " unreadable", lambda w, route=route: w.update(broken=route)) for why, route in (
            ("check runs are", "/check-runs\\?"), ("commit statuses are", "/status\\?"), ("review threads are", "graphql"))]
        for reason, change in cases:
            with self.subTest(reason):
                posts, text = self.world(change)
                self.assertIn(reason, text)
                self.assertIn("conclusion=failure", posts[0])
        moving = {"seq": [{"state": "OPEN", "isDraft": False, "mergeable": "MERGEABLE", "baseRefName": "staging", "headRefOid": c * 40} for c in "abcdef"]}
        posts, _ = self.world(lambda w: w.update(pr=moving))
        self.assertIn("head_sha=%s -f status=completed -f conclusion=failure" % ("f" * 40), posts[0], "a moving head is never green")

    def test_ready_workflow_template(self):
        text = template("kojo-ready.yml")
        for part in ("on:\n  push:\n  check_run:\n    types: [completed]\n  check_suite:\n    types: [completed]\n  pull_request:\n"
                     "    types: [opened, synchronize, reopened, ready_for_review, edited]\n  pull_request_review:\n",
                     "permissions:\n  checks: write\n  contents: read\n  pull-requests: read\n  statuses: read\n", "    name: kojo-ready-eval\n"):
            self.assertIn(part, text)
        self.assertNotIn("- uses:", text)

    def packet(self, code, base="staging", prs=(), run=None, url=RUN_URL, green=(), **pr):  # C9
        ready = [{"name": "kojo-ready", "status": "COMPLETED", "conclusion": "SUCCESS"}]
        view = {"headRefOid": SHA, "baseRefName": base, "mergeable": "MERGEABLE", "state": "OPEN", "labels": [], "statusCheckRollup": ready}
        self.gh(prs, [["^pr view 7", dict(view, **pr)]] + [["^pr view %d " % n, {"statusCheckRollup": ready}] for n in green] + [["^pr view", {"statusCheckRollup": []}],
                ["compare/%s\\.\\.\\.%s" % (base, SHA), {"behind_by": 0}], ["graphql", {"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": []}}}}}],
                ["check-runs/42", dict({"name": "kojo-ready", "status": "completed", "conclusion": "success", "head_sha": SHA}, **(run or {}))]])
        text = self.expect(code, "ready", "--pr", "7", "--repo", "o/r", "--sha", SHA, "--critic-sha", SHA, "--witness-sha", SHA, *(["--ready-run", url] if url else []),
                           has="NOT READY" if code else "READY")
        self.assertIsNone(re.search("--delete-branch|rebase|--draft", text))
        self.assertNotIn("pr merge", self.log(), "it prints the merge, never runs it")
        return text.splitlines()[-1]

    def test_ready_packet(self):
        self.assertEqual(self.packet(0), "gh pr merge 7 --merge")
        one, two = pulls((PARENT, "staging")), pulls((PARENT, "staging"), (CHILD, PARENT))
        self.assertEqual(self.packet(0, PARENT, one), "gh pr merge 1 --merge && gh pr edit 7 --base staging")
        self.assertEqual(self.packet(0, PARENT, one, green=[1]), "gh pr merge 1 --merge && gh pr edit 7 --base staging && gh pr merge 7 --merge")
        self.assertEqual(self.packet(0, CHILD, two, green=[1, 2]), "gh pr merge 1 --merge && gh pr edit 2 --base staging && gh pr merge 2 --merge"
                         " && gh pr edit 7 --base staging && gh pr merge 7 --merge")
        self.assertEqual(self.packet(0, CHILD, two, green=[1]), "gh pr merge 1 --merge && gh pr edit 2 --base staging")
        self.packet(0, url="https://github.com/o/r/pull/7/checks?check_run_id=42")
        for bad in ({"url": None}, {"url": "https://github.com/o/r/actions/runs/42"}, {"run": {"head_sha": OLD}}, {"run": {"conclusion": "failure"}},
                    {"run": {"status": "in_progress", "conclusion": None}}, {"run": {"name": "ci"}}, {"base": PARENT}, {"base": "main"}, {"mergeable": "CONFLICTING"}):
            with self.subTest(bad):
                self.packet(1, **bad)
        done = lambda name, conclusion: {"name": name, "status": "COMPLETED", "conclusion": conclusion}
        self.gh(routes=[["pr view 7", {"headRefOid": SHA, "state": "OPEN", "statusCheckRollup": [done("ci", "SUCCESS"), done("kojo-ready", "FAILURE")]}]])
        self.expect(0, "watch", "--pr", "7", "--timeout", "0")


if __name__ == "__main__":
    unittest.main()
