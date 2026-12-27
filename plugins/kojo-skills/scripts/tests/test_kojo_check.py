#!/usr/bin/env python3
"""Tests for kojo-check.py. Standard library only: python3 -m unittest discover scripts/tests"""
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
KC = os.path.join(HERE, "..", "kojo-check.py")
SHA = "a" * 40


def run(args, cwd=None, env=None):
    r = subprocess.run([sys.executable, KC, *args], cwd=cwd, env=env, capture_output=True, text=True)
    return r.returncode, r.stdout


def sh(cmd, cwd):
    subprocess.run(cmd, cwd=cwd, shell=True, check=True, capture_output=True)


class GitRepo(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.origin = os.path.join(self.tmp, "origin.git")
        self.repo = os.path.join(self.tmp, "repo")
        sh("git init -q --bare -b staging %s" % self.origin, self.tmp)
        sh("git init -q -b staging repo && cd repo && git config user.email t@t && git config user.name t "
           "&& git remote add origin %s && echo a > a.txt && git add . && git commit -qm init && git push -q origin staging" % self.origin, self.tmp)
        sh("git checkout -q -b kojo/APP-1-x", self.repo)

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def write(self, path, lines):
        p = os.path.join(self.repo, path)
        os.makedirs(os.path.dirname(p) or ".", exist_ok=True)
        with open(p, "w") as f:
            f.write("".join("line %d\n" % i for i in range(lines)))
        sh("git add -A && git commit -qm change", self.repo)

    def test_fresh_and_stale(self):
        self.assertEqual(run(["fresh"], self.repo)[0], 0)
        other = os.path.join(self.tmp, "other")
        sh("git clone -q %s other && cd other && git config user.email t@t && git config user.name t "
           "&& echo b > b.txt && git add . && git commit -qm moved && git push -q origin staging" % self.origin, self.tmp)
        self.assertEqual(run(["fresh"], self.repo)[0], 10)

    def test_slice_size(self):
        self.write("src/x.ts", 900)
        self.assertEqual(run(["slice-size"], self.repo)[0], 0)
        self.write("package-lock.json", 5000)
        self.assertEqual(run(["slice-size"], self.repo)[0], 0, "lockfiles are excluded")
        self.write("src/y.ts", 200)
        self.assertEqual(run(["slice-size"], self.repo)[0], 12)

    def test_tier0(self):
        self.write("src/ui/button.tsx", 10)
        self.assertEqual(run(["tier0"], self.repo)[0], 0)
        for path in ("db/migrations/001.sql", "api.proto", ".github/workflows/ci.yml", "src/auth/login.ts", "src/telemetry/x.ts"):
            sh("git reset -q --hard origin/staging", self.repo)
            self.write(path, 3)
            code, outp = run(["tier0"], self.repo)
            self.assertEqual(code, 13, path)
            self.assertIn("MISS", outp)

    def test_tier0_unknown_is_not_tier0(self):
        self.assertEqual(run(["tier0"], self.repo)[0], 13, "empty diff")
        self.assertEqual(run(["tier0", "--base", "origin/nope"], self.repo)[0], 13, "bad base")


class Pure(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def f(self, name, text):
        p = os.path.join(self.tmp, name)
        with open(p, "w") as fh:
            fh.write(textwrap.dedent(text))
        return p

    def test_branch_name(self):
        self.assertEqual(run(["branch-name", "kojo/APP-12-fix-login"])[0], 0)
        self.assertEqual(run(["branch-name", "kojo/APP-12-proto-new-nav"])[0], 0)
        self.assertEqual(run(["branch-name", "kojo/APP-12-fix-login", "--key", "KOJO"])[0], 1)
        for bad in ("feature/x", "kojo/app-12-x", "kojo/APP-x-y", "kojo/APP-12-Fix", "kojo/APP-12-" + "a" * 41):
            self.assertEqual(run(["branch-name", bad])[0], 1, bad)

    def test_hashes_are_stable_and_scoped(self):
        spec = """\
        # Spec v1
        **Spec hash:** sha256:<x>
        <!-- contract:begin -->
        - **C1:** works
        <!-- contract:end -->
        ## Sources
        """
        a = self.f("a.md", spec)
        b = self.f("b.md", spec.replace("## Sources", "## Sources\n- new source"))
        ca, sa = run(["hash", "contract", a])[1], run(["hash", "spec", a])[1]
        cb, sb = run(["hash", "contract", b])[1], run(["hash", "spec", b])[1]
        self.assertEqual(ca, cb, "contract hash ignores text outside the contract")
        self.assertNotEqual(sa, sb, "spec hash covers everything below the hash line")
        self.assertTrue(ca.startswith("sha256:"))
        self.assertEqual(run(["hash", "contract", self.f("c.md", "no markers\n")])[0], 1)

    def test_failsig_dedup(self):
        log = self.f("log.txt", "2026-12-12T10:00:01Z step\nError: boom in 12ms\n")
        log2 = self.f("log2.txt", "2026-12-12T11:22:33Z step\nError: boom in 99ms\n")
        state = os.path.join(self.tmp, "state")
        base = ["failsig", "--card", "APP-1", "--sha", SHA, "--check", "test", "--status", "failure", "--state", state]
        self.assertEqual(run(base + ["--log", log])[0], 0)
        self.assertEqual(run(base + ["--log", log, "--record"])[0], 0)
        self.assertEqual(run(base + ["--log", log2])[0], 20, "timestamps and durations do not change the signature")
        self.assertEqual(run(base[:-2] + ["--log", log] + ["--state", state, "--status", "cancelled"])[0], 0)

    def test_pr_body(self):
        good = self.f("good.md", "## Why\nx\n| Criterion | Before | After | Proof |\n|---|---|---|---|\n```\nok\n```\nWritten by Kojo (Maker)\n")
        self.assertEqual(run(["pr-body", good])[0], 0)
        bad = self.f("bad.md", "## Why\nx \u2014 y\n")
        code, outp = run(["pr-body", bad])
        self.assertEqual(code, 14)
        self.assertIn("em dash", outp)
        docs = self.f("docs.md", "Decisions logged\n| Decision | Choice | Why |\nGuide changes\nNone\nWritten by Kojo (Scribe)\n")
        self.assertEqual(run(["pr-body", "--docs", docs])[0], 0)
        self.assertEqual(run(["pr-body", "--docs", good])[0], 14)


class FakeGh(unittest.TestCase):
    """Runs ready and watch against a fake gh that serves JSON fixtures."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        gh = os.path.join(self.tmp, "gh")
        with open(gh, "w") as f:
            f.write(textwrap.dedent("""\
                #!/usr/bin/env python3
                import json, os, sys
                d = json.load(open(os.environ["FAKE_GH"]))
                a = " ".join(sys.argv[1:])
                key = next((k for k in ("graphql", "compare", "contents", "statuses", "logs", "jobs", "runs") if k in a), "repo" if a.startswith(("repo view", "api repos/")) else "pr")
                if key not in d:
                    sys.exit(1)
                print(d[key] if isinstance(d[key], str) else json.dumps(d[key]))
                """))
        os.chmod(gh, os.stat(gh).st_mode | stat.S_IXUSR)
        self.env = dict(os.environ, PATH=self.tmp + os.pathsep + os.environ["PATH"], FAKE_GH=os.path.join(self.tmp, "d.json"))

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def fixture(self, **over):
        pr = {"headRefOid": SHA, "baseRefName": "staging", "mergeable": "MERGEABLE", "state": "OPEN", "labels": [], "reviews": [],
              "statusCheckRollup": [{"name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS", "completedAt": "2"},
                                    {"name": "ci", "status": "COMPLETED", "conclusion": "FAILURE", "completedAt": "1"}]}
        pr.update(over.pop("pr", {}))
        d = {"pr": pr, "repo": {"default_branch": "main", "nameWithOwner": "o/r"}, "compare": {"behind_by": 0},
             "contents": {"content": "eyJ0cnVzdGVkVmVyZGljdExvZ2luIjogInQifQ=="},  # {"trustedVerdictLogin": "t"}
             "statuses": "\n".join(json.dumps({"id": 1, "context": "kojo/" + s, "state": "success", "login": "t"}) for s in ("critic", "sentinel", "witness")),
             "jobs": {"id": 1, "run_id": 2, "name": "kojo-ready", "status": "completed"}, "logs": "kojo-ready success pr=1 sha=" + SHA,
             "runs": {"path": ".github/workflows/kojo-ready.yml", "event": "status", "head_branch": "main"},
             "graphql": {"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [{"isResolved": True}]}}}}}}
        d.update(over)
        with open(self.env["FAKE_GH"], "w") as f:
            json.dump(d, f)

    def ready(self, *extra):
        return run(["ready", "--pr", "1", "--sha", SHA, "--critic-sha", SHA, "--witness-sha", SHA,
                    "--ready-run", "https://github.com/o/r/actions/runs/2/job/1", *extra], env=self.env)

    def test_ready_true_only_when_everything_holds(self):
        self.fixture()
        self.assertEqual(self.ready()[0], 0, "latest run of a check wins")

    def test_ready_blockers(self):
        cases = [
            {"pr": {"headRefOid": "b" * 40}},
            {"pr": {"baseRefName": "main"}},
            {"pr": {"mergeable": "CONFLICTING"}},
            {"pr": {"mergeable": "UNKNOWN"}},
            {"pr": {"labels": [{"name": "kojo:stop"}]}},
            {"pr": {"statusCheckRollup": []}},
            {"pr": {"statusCheckRollup": [{"name": "ci", "status": "IN_PROGRESS", "conclusion": None}]}},
            {"compare": {"behind_by": 2}},
            {"graphql": {"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [{"isResolved": False}]}}}}}},
        ]
        for c in cases:
            self.fixture(**json.loads(json.dumps(c)))
            self.assertEqual(self.ready()[0], 1, c)

    def test_ready_gates_and_unknown(self):
        self.fixture()
        self.assertEqual(run(["ready", "--pr", "1", "--sha", SHA, "--critic-sha", SHA], env=self.env)[0], 1, "no Witness")
        self.assertEqual(self.ready("--flagged")[0], 1, "flagged needs Sentinel")
        self.assertEqual(self.ready("--flagged", "--sentinel-sha", SHA)[0], 0)
        self.fixture(compare=None)
        os.remove(self.env["FAKE_GH"])
        self.assertEqual(self.ready()[0], 3, "gh failure is unknown, never ready")

    def test_ready_sentinel_parity_with_rust(self):
        # Shared with crates/kojo-core/tests/ready_sentinel_parity.rs: both gates must agree.
        cases = json.load(open(os.path.join(os.path.dirname(__file__), "fixtures", "ready-sentinel-parity.json")))
        for c in cases:
            self.fixture(pr={"labels": [{"name": n} for n in c["labels"]]})
            code, outp = self.ready(*(["--flagged"] if c["flagged"] else []))[:2]
            self.assertEqual("Sentinel clear" in outp, c["sentinel"], c)
            self.assertEqual(code, 1 if c["sentinel"] else 0, c)
            self.fixture(pr={"labels": [{"name": n} for n in c["labels"]]})
            extra = (["--flagged"] if c["flagged"] else []) + ["--sentinel-sha", SHA]
            self.assertEqual(self.ready(*extra)[0], 0, c)

    def test_watch_exit_codes(self):
        w = ["watch", "--pr", "1", "--interval", "0", "--no-checks-after", "0", "--timeout", "0", "--sha", SHA]
        self.fixture()
        self.assertEqual(run(w, env=self.env)[0], 0)
        self.fixture(pr={"reviews": [{"id": "r1", "state": "CHANGES_REQUESTED"}]})
        self.assertEqual(run(w + ["--include-existing-reviews"], env=self.env)[0], 2)
        self.fixture(pr={"statusCheckRollup": [{"name": "ci", "status": "COMPLETED", "conclusion": "FAILURE"}]})
        self.assertEqual(run(w, env=self.env)[0], 3)
        self.fixture(pr={"statusCheckRollup": []})
        self.assertEqual(run(w, env=self.env)[0], 3)
        self.fixture(pr={"headRefOid": "b" * 40})
        self.assertEqual(run(w, env=self.env)[0], 4)
        self.fixture(pr={"mergeable": "CONFLICTING"})
        self.assertEqual(run(w, env=self.env)[0], 5)
        self.fixture(pr={"statusCheckRollup": [{"name": "ci", "status": "QUEUED"}]})
        self.assertEqual(run(w, env=self.env)[0], 6)
        self.fixture(pr={"state": "MERGED"})
        self.assertEqual(run(w, env=self.env)[0], 7)


if __name__ == "__main__":
    unittest.main()
