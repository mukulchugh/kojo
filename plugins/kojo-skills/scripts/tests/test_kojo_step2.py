"""The review loop, watchdog, merge listener, stack root, companion tests and docs gate, against a fake gh and real git."""
import base64
import contextlib
import importlib.util
import io
import json
import os
import re
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_kojo_post_ship as ship  # noqa: E402  the same temp repo, runner and workflow reader as Step 1

A, B, C = "a" * 40, "b" * 40, "c" * 40
BRANCH, CHILD, MAIN = "kojo/APP-7-loop", "kojo/APP-8-child", {"": {"default_branch": "main"}}
link = lambda name: "https://cursor.com/agents/bc-" + name
clock = lambda minute: "2026-12-26T%02d:%02d:00Z" % (3 + minute // 60, minute % 60)  # minutes after 03:00
module = importlib.util.spec_from_file_location("kojo_check_step2", ship.CHECK)
kojo = importlib.util.module_from_spec(module)
module.loader.exec_module(kojo)


def pr(number=7, head=BRANCH, base="staging", state="OPEN", **more):
    return dict({"number": number, "headRefName": head, "baseRefName": base, "headRefOid": A, "state": state, "labels": [], "body": ""}, **more)


class Step2(unittest.TestCase):
    git, commit, write_file, sh, bash, expect, log = (getattr(ship.PostShip, n) for n in ("git", "commit", "write_file", "sh", "bash", "expect", "log"))
    gh = lambda self: self.world()

    def setUp(self):
        ship.PostShip.setUp(self)
        (self.tmp / "bin/gh").write_text('#!/bin/sh\nexec "%s" "%s" "$@"\n' % (sys.executable, ship.HERE / "fixtures/step2/world-gh.py"))
        self.env.pop("LINEAR_API_KEY", None)

    def world(self, *prs, **more):
        self.state.write_text(json.dumps(dict({"prs": prs or [pr()], "comments": [], "statuses": {}, "files": ["src/a.py"], "runs": [], "api": MAIN, "login": ship.LOGIN}, **more)))
        Path(str(self.state) + ".log").write_text("")

    def edit(self, change):
        w = json.loads(self.state.read_text())
        change(w)
        self.state.write_text(json.dumps(w))

    def post(self, station, result, minute=0, sha=A, login=ship.LOGIN):
        self.edit(lambda w: w["statuses"].setdefault(sha, []).append(dict(ship.status("kojo/" + station, {"PASS": "success", "BLOCK": "failure"}[result], login, len(w["statuses"][sha]) + 1), created_at=clock(minute))))

    def loop(self):
        """The state in the one loop comment. It must be only JSON, and never hold a verdict."""
        bodies = [c["body"] for c in json.loads(self.state.read_text())["comments"] if c["user"]["login"] == ship.LOGIN]
        self.assertEqual((len(bodies), bodies[0].split("\n")[0]), (1, "<!-- kojo-loop -->"))
        self.assertNotRegex(bodies[0], "PASS|BLOCK|success|failure")
        return json.loads(bodies[0].split("\n", 1)[1])

    def tick(self, want, minute=0):
        self.assertEqual(self.expect(0, "loop", "tick", "--pr", "7", "--repo", "o/r", "--now", clock(minute)), want + "\n")

    def start(self, *extra, card="APP-7", code=0):
        return self.expect(code, "loop", "start", "--pr", "7", "--card", card, "--repo", "o/r", "--now", clock(0), *extra)

    def beat(self, station, minute=0, name=None, *extra):
        self.expect(0, "heartbeat", "--pr", "7", "--repo", "o/r", "--station", station, "--run", link(name or station), "--now", clock(minute), *extra)

    def test_loop_state(self):  # C1
        both = "LAUNCH critic fresh readonly sha={0}\nLAUNCH sentinel fresh readonly sha={0}\n".format(A)
        self.assertTrue(self.start("--dry-run").startswith(both + "<!-- kojo-loop -->\n{"))
        self.assertNotIn("--input", self.log(), "a dry run writes nothing")
        comment = lambda n, login, body: self.edit(lambda w: w["comments"].append({"id": n, "body": "<!-- kojo-loop -->\n" + body, "user": {"login": login}}))
        for n, login in ((1, "mallory"), (2, ship.BOT)):
            comment(n, login, json.dumps({"round": 3, "head": A, "maker_session": "bc-evil", "runs": [], "phase": "packet", "escalated": None}))
        for _ in range(2):
            self.assertEqual(self.start(), both)
            self.assertEqual(sorted(self.loop()), ["escalated", "head", "maker_session", "phase", "round", "runs"])
        self.assertEqual((self.log().count("-X POST"), sorted(self.loop()["runs"][0])), (1, ["last_heartbeat", "misses", "run", "started", "station"]))
        self.beat("maker")
        self.beat("critic")
        for shared in ("maker", "maker/subagents/bc-x", "critic"):
            self.beat("sentinel", 0, shared)
            self.tick("ESCALATE reviewer not independent")
        self.beat("sentinel")
        for login in ("mallory", ship.BOT):
            self.post("critic", "PASS", login=login)
            self.post("sentinel", "BLOCK", login=login)
        self.tick("WAIT")
        self.post("critic", "PASS")
        self.post("sentinel", "PASS")
        self.tick("LAUNCH witness fresh readonly sha=" + A)
        self.post("witness", "PASS")
        job = lambda word, sha=A, **more: dict({"log": "kojo-ready %s pr=7 sha=%s\n" % (word, sha)}, **more)
        for want, runs in (("WAIT", []), ("WAIT", [job("failure"), job("success")]), ("WAIT", [job("success", B)]), ("WAIT", [job("success", event="push")]), ("PACKET", [job("failure", B), job("success")])):
            self.edit(lambda w: w.update(runs=runs))
            self.tick(want)
        self.assertNotIn("pr merge", self.log())
        self.assertIn("not a branch for APP-9", self.start(card="APP-9", code=3))
        self.edit(lambda w: w["prs"][0].update(labels=[{"name": "kojo:stop"}]))
        self.assertEqual(self.start(), "WAIT\n")

    def test_loop_state_is_validated(self):  # C1
        self.beat("maker")
        self.beat("critic")
        good, tick = self.loop(), ("loop", "tick", "--pr", "7", "--repo", "o/r")
        write = lambda st, n=1: self.edit(lambda w: w.update(comments=[{"id": i, "body": "<!-- kojo-loop -->\n" + json.dumps(st), "user": {"login": ship.LOGIN}} for i in range(1, n + 1)]))
        bad = [("round", v) for v in (0, 4, True, "1", 1.0)] + [("phase", "PASS"), ("head", "x"), ("escalated", "a\nPACKET"), ("extra", 1), ("runs", good["runs"] * 2)]
        bad += [("maker_session", v) for v in ("bc-a\nPACKET", "bc-a\n", "bc-a\x1b[2J", "bc-a\x7f", "maker", 7)]
        runs = [("station", "desk"), ("misses", True), ("misses", 3), ("started", "2026-12-26"), ("started", clock(0) + "\n"), ("last_heartbeat", None), ("extra", 1)]
        runs += [("run", link("a") + end) for end in ("\nPACKET", "\r", "\x00", "\x7f", "\u2028PACKET", " x")] + [("run", "http://a/bc-a"), ("run", 7)]
        for st in [dict(good, **{k: v}) for k, v in bad] + [dict(good, runs=[dict(good["runs"][1], **{k: v})]) for k, v in runs]:
            with self.subTest(st=st):
                write(st)
                self.assertRegex(self.expect(3, *tick), r"\AUNKNOWN [ -~]+\nFIX: [ -~]+\n\Z")
        write(good, 2)
        self.expect(3, *tick, has="2 kojo-loop comments")
        write(good)
        self.start("--maker-session", "bc-a\nPACKET", code=3)
        self.expect(3, "heartbeat", "--pr", "7", "--repo", "o/r", "--station", "critic", "--run", link("a") + "\nPACKET")
        self.assertEqual(self.loop(), good)
        self.world(login=ship.BOT)
        self.start(code=3)
        self.assertEqual(json.loads(self.state.read_text())["comments"], [], "a comment nobody trusts is taken back")

    def test_loop_rounds(self):  # C2
        push = lambda sha: self.edit(lambda w: w["prs"][0].update(headRefOid=sha))
        self.start()
        for station in ("maker", "critic", "sentinel"):
            self.beat(station, 50)
        self.post("sentinel", "BLOCK", 54)  # PR 46: Sentinel blocked at 03:54:59 while Critic ran until 04:31:14
        self.tick("FIX maker_session=bc-maker", 55)
        self.tick("WAIT", 56)
        for station in ("critic", "maker"):
            self.beat(station, 80)
        self.post("critic", "BLOCK", 91)
        self.tick("FIX maker_session=bc-maker", 92)
        self.tick("WAIT", 93)
        self.assertEqual((self.loop()["phase"], self.loop()["round"]), ("fix", 1))
        push(B)
        for station in ("critic", "sentinel"):
            self.tick("LAUNCH %s fresh readonly sha=%s" % (station, B), 95)
        self.assertEqual((self.loop()["round"], [r["station"] for r in self.loop()["runs"]]), (2, ["critic", "sentinel"]))
        self.post("critic", "BLOCK", 97, B)
        self.tick("ESCALATE round cap", 98)
        for sha in (C, A):
            push(sha)
            self.tick("ESCALATE round cap", 99)
        self.assertEqual(self.start(), "ESCALATE round cap\n")
        self.world()
        self.post("critic", "BLOCK")
        self.tick("ESCALATE maker session unknown")

    def test_watchdog(self):  # C3
        for station, limit, *extra in (("critic", 15), ("sentinel", 15), ("witness", 30), ("maker", 45), ("critic", 10, "--queued"), ("maker", 10, "--queued")):
            with self.subTest(station=station, extra=extra):
                self.world()
                for other in set(ship.STATIONS) - {station} if station != "maker" else ():
                    self.post(other, "PASS")
                self.beat(station, 0, None, *extra)
                self.tick("WAIT", limit)
                self.tick("RETRY " + station, limit + 1)
                self.tick("WAIT", 2 * limit)
                for late in (2 * limit + 2, 2 * limit + 5):
                    self.tick("ESCALATE %s silent %dm run %s" % (station, late, link(station)), late)
                self.beat(station, 2 * limit + 6, station + "-2", *extra)
                self.assertEqual([r["misses"] for r in self.loop()["runs"]], [0])
                self.tick("RETRY " + station, 3 * limit + 7)
        routine = json.loads((ship.TOP / "routines/loop-watchdog.json").read_text())
        self.assertEqual((routine["station"], routine["trigger"]), ("desk", {"schedule": "*/10 * * * *", "timezone": "UTC"}))
        for part in ("loop tick --pr", "on-merge --pr", "non-draft", "kojo/"):
            self.assertIn(part, routine["prompt"])

    def on_merge(self, code, state=None, *extra):
        """Runs on-merge with a Linear that answers state, or with no token. Returns (output, the mutations sent)."""
        sent, text = [], io.StringIO()

        def linear(req, timeout):
            sent.append(json.loads(req.data))
            self.assertEqual(req.get_header("Authorization"), "lin_secret")
            if state == "error":
                raise OSError("bad key lin_secret")
            states = [{"id": "s1", "name": "Shipped", "position": 1}, {"id": "s2", "name": "Done", "position": 2}]
            return io.BytesIO(json.dumps({"data": {"issue": {"id": "i", "state": {"type": state}, "team": {"states": {"nodes": states}}}, "issueUpdate": {"success": True}}}).encode())
        with mock.patch.dict(os.environ, dict(self.env, **({"LINEAR_API_KEY": "lin_secret"} if state else {}))), mock.patch("urllib.request.urlopen", linear), contextlib.redirect_stdout(text), contextlib.chdir(self.repo):
            self.assertEqual(kojo.main(["on-merge", "--pr", "7", "--card", "APP-7", "--repo", "o/r", *extra]), code, text.getvalue())
        self.assertNotRegex(text.getvalue() + self.log(), "lin_secret|--delete-branch|pr merge|-X")
        return text.getvalue(), [s["variables"] for s in sent if "issueUpdate" in s["query"]]

    def test_on_merge(self):  # C4
        text, moved = self.on_merge(31, "started")
        self.assertEqual(("FIX:" in text, moved), (True, []))
        self.world(pr(state="MERGED"), pr(8, CHILD, BRANCH), pr(9, "kojo/APP-9-top", CHILD))
        self.assertEqual(self.on_merge(0), ("gh pr edit 8 --base staging\nLINEAR APP-7 -> Done (manual)\n", []))
        self.assertEqual(self.on_merge(0, "started", "--root", "main"), ("gh pr edit 8 --base main\nLINEAR APP-7 -> Done\n", [{"id": "i", "s": "s2"}]))
        self.assertEqual(self.on_merge(0, "started", "--dry-run")[1], [])
        self.assertIn("bad key ***", self.on_merge(3, "error")[0])
        self.edit(lambda w: w["prs"][1].update(baseRefName="staging"))
        text, moved = self.on_merge(0, "completed")
        self.assertEqual((text.count("already done"), "gh pr edit" in text, moved), (2, False, []))
        self.world(pr(state="MERGED"), pr(8, CHILD, BRANCH), pr(9, CHILD, "main"))
        self.assertIn("2 open PRs", self.on_merge(27)[0])

    def test_single_trigger(self):  # C5
        for name in ("ci-templates/validate.yml", ".github/workflows/validate.yml"):
            on = re.search(r"(?ms)^on:\n(.*?)^\w", (ship.TOP / name).read_text()).group(1)
            self.assertEqual(re.sub(r" *#.*\n", "", on), "  push:\n    branches: [main, staging]\n  pull_request:\n")
        self.assertEqual(re.findall(r"(?m)^  (\w+):$", ship.template("kojo-ready.yml").split("\nconcurrency:")[0]), ["workflow_run", "status", "workflow_dispatch"])
        functions = [re.search(r" {10}stack_root\(\) \{.*?\n {10}\}\n", ship.template(n), re.S).group() for n in ("kojo-gates.yml", "kojo-ready.yml")]
        self.assertEqual(*functions)
        config = lambda branch: {"content": base64.b64encode(json.dumps({"repo": {"defaultBaseBranch": branch}}).encode()).decode()}

        def roots(root, *flag, **api):
            self.world(pr(state="MERGED"), pr(8, CHILD, BRANCH), pr(9, "kojo/APP-9-x", "nope"), api=dict(api, **MAIN, graphql={"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": []}}}}}))
            self.expect(0, "stack-check", "--base", root, *flag)
            self.expect(27, "stack-check", "--base", "nope", *flag, has="neither %s nor" % root)
            self.expect(0, "stack-open", "--branch", CHILD, "--dry-run", *flag, has="base=%s\n" % root)
            self.expect(1, "ready", "--pr", "9", "--sha", A, "--repo", "o/r", *flag, has="nope is neither %s nor" % root)
            self.expect(0, "on-merge", "--pr", "7", "--card", "APP-7", "--repo", "o/r", *flag, has="--base %s\n" % root)
            for base, code in ((root, 0), ("nope", 1)) if not flag else ():
                self.assertEqual(self.bash("kojo-gates.yml", "Gate (a)", BASE_REF=base)[0], code, (root, base))
        roots("staging", **{"/branches/staging": {"name": "staging"}})
        self.git("push", "-q", "origin", "staging:main", "staging:develop")
        self.git("symbolic-ref", "HEAD", "refs/heads/main", cwd=self.tmp / "origin.git")
        self.git("push", "-q", "origin", ":staging")
        roots("main")
        self.write_file("kojo.json", '{"repo": {"defaultBaseBranch": "develop"}}')
        roots("develop", **{"/contents/kojo.json": config("develop")})
        roots("release", "--root", "release")

    def test_companions(self):  # C6
        old = {"tests/test_app.py": 'from app import run\n\n\ndef test_run():\n    for n in (1, 2):\n        d = {"n": n}\n        assert run("x", n) == 1\n\n\ndef test_other():\n    assert run("y") == 2\n',
               "tests/app.rs": "use app::run;\n#[test]\nfn runs() {\n    assert_eq!(run(1), 1);\n}\n", "tests/x.test.ts": 'import { run } from "../src/app";\nimport "../src/app";\nrequire("../src/app");\neval("run()");\nexpect(run(1)).toBe(1);\n',
               "tests/other.test.ts": 'import { y } from "./y";\n', "tests/helper.sh": "# app.py\n", "protected/app.test.ts": 'import { run } from "../app";\n'}
        self.sh("mkdir", "src", "tests", "protected")
        for name, text in dict(old, **{"src/app.py": "def run(x, n=0):\n    return 1\n", "kojo.json": json.dumps({"boundaries": {"protectedPaths": ["protected/**"]}}), "spec.md": "# Spec\n**Allowed paths:** `src/app.py`\n"}).items():
            self.write_file(name, text)
        self.commit("staging", "base.txt")
        found = "COMPANION tests/app.rs\nCOMPANION tests/test_app.py\nCOMPANION tests/x.test.ts\n"
        self.assertTrue(self.expect(0, "companions", "--spec", "spec.md").startswith(found + "OK"))
        self.write_file("src/app.py", "def run(x, n=0, z=1):\n    return 2\n")
        self.assertTrue(self.expect(0, "companions", "--spec", "spec.md").startswith(found + "OK"))
        py, rs, ts = "tests/test_app.py", "tests/app.rs", "tests/x.test.ts"
        steer = [(15, ts, word + '"../src/app"', word + '"../src/other"') for word in ("from ", "import ", "require(")] + [(15, ts, "run()", "0"), (0, ts, "toBe(1)", "toBe(2)")]
        for code, name, *swap in (*steer, (0, py, "== 1", "== 2"), (0, py, 'run("y")', 'run("y", z=3)'), (0, py, "(1, 2)", "(1, 2, 3)"), (15, py, 'run("y")', "2"), (15, py, 'run("y")', 'run("y") or 2'), (0, rs, "run(1), 1", "run(1, 5), 2"),
                                  (15, py, "(1, 2)", "(1,)"), (15, py, '"n": n', ""), (15, py, 'assert run("y") == 2', "return"), (15, py, "def test_other", "def other"), (15, py, "def test_run", "@unittest.skip\ndef test_run"),
                                  (15, py, "(1, 2)", '(1, pytest.param(2, marks=pytest.mark.xfail))'), (15, py, '\n\n\ndef test_other():\n    assert run("y") == 2', ""), (15, py, None), (15, rs, "#[test]", "#[test]\n#[ignore]"),
                                  (15, rs, "#[test]\n", ""), (15, "tests/other.test.ts", '"./y"', '"./z"'), (15, "protected/app.test.ts", "../app", "../b"), (15, "tests/test_new.py", None, "import app\n"), (15, "src/b.py", None, "x = 1\n")):
            with self.subTest(name=name, swap=swap):
                if swap == [None]:
                    (self.repo / name).unlink()
                else:
                    self.write_file(name, old[name].replace(*swap) if swap[0] else swap[1])
                text = self.expect(code, "scope", "--spec", "spec.md", "--base", "origin/staging")
                self.assertEqual("COMPANION " + name in text, code == 0, text)
                self.git("clean", "-qfd", "tests", "src")
                self.git("checkout", "-q", "--", "tests", "protected")

    def test_companions_cannot_be_gutted(self):  # C6
        path = self.write_file("test_x.py", "")
        for old, new, ok in (("self.assertEqual(run(cmd), 0)", "self.assertEqual(0, 0)", 0), ("self.assertEqual(run(cmd), 0)", "self.assertEqual(run(cmd), 1)", 1), ("eq(run(x), y)", "eq(y, y)", 0), ("eq(run(x), 0)", "eq(0, 0, run(x))", 0),
                             ("assert (run(x))", "assert (run(x), 0)", 0), ("assert (run(x))", "assert (run(x),)", 0), ("assert (0)", "assert (0, 1)", 0), ("assert any([run(x)])", "assert any([run(x), 1])", 0), ("assert run(x) or 0", "assert run(x) or 1", 0),
                             ('eq(f"{run(x)}", "1")', 'eq(f"1", "1")', 0), ("eq(run(x) == 1)", "eq(run(x) != 1)", 0), ("@skipIf(\n    False, 1)", "@skipIf(\n    True, 1)", 0), ("for i in range(3): a()", "for i in range(0): a()", 0),
                             ("if 0: a()", "if 1: a()", 0), ("run([1, -2], {'a': 1})", "run([1, -3, 4], {'a': 2, 'b': 3}, c=5)", 1)):
            with self.subTest(old=old, new=new), contextlib.chdir(self.repo), mock.patch.object(kojo, "git", lambda *a: mock.Mock(stdout=old)):
                self.write_file(path, new)
                self.assertEqual(kojo.edit_problem("base", path) is None, bool(ok))
        no = ["x.test.deploy.sh", "x.test.deploy.ts", "tests/deploy.sh", "tests/conftest.py", "conftest.py", ".github/tests/a.test.ts", "db/migrations/test_a.py", "tests/kojo.json", "kojo.json"]
        yes = ["tests/a.py", "a/__tests__/b.tsx", "a.test.ts", "b.spec.js", "c_test.go", "test_d.py"]
        answer = lambda *a, **k: mock.Mock(stdout="\n".join(no + yes) if a[0] == "ls-tree" else "app.py")
        with mock.patch.object(kojo, "git", answer):
            self.assertEqual(kojo.companion_tests({}, "base", "**Allowed paths:** `src/app.py`", ["src/app.py"]), yes)

    def test_docs_gate(self):  # C7
        def gate(code, body="", files=("src/a.py", "plugins/x/skills/y/SKILL.md"), child=False):
            self.world(pr(body=body), *[pr(8, CHILD, BRANCH)] * child, files=files)
            return self.expect(code, "docs-gate", "--pr", "7", "--repo", "o/r")
        self.assertEqual(gate(0, child=True), "")
        gate(32)
        self.assertIn("/compare/staging...%s" % A, self.log(), "the whole stack is read")
        for files in (["docs/a.png"], ["src/a.py", "README.md"]):
            gate(0, files=files)
        for code, note in ((0, "README.md, docs/"), (0, "`docs/guide.md`"), (32, "<paths>"), (32, "n/a"), (32, "nothing"), (32, "")):
            gate(code, "Why\r\n\r\nGuide changes: None: checked %s\r\nmore" % note)
        gate(32, "<!-- \nGuide changes: None: checked docs/\n-->")
