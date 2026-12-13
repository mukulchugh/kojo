#!/usr/bin/env python3
"""Tests for the v2 kojo-check gates (D-037, D-038) reading kojo.json (v2.1.0). Standard library only."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
KC = os.path.join(HERE, "..", "kojo-check.py")
STARTER = os.path.join(HERE, "..", "..", "schemas", "starter.kojo.json")


def kojo_json(**design):
    """A valid kojo.json for the test repo: the shipped starter with base staging."""
    with open(STARTER) as f:
        cfg = json.load(f)
    cfg.pop("$schema", None)
    cfg["repo"].update({"name": "acme/app", "defaultBaseBranch": "staging", "ownerHandle": "owner", "issueKeyPattern": "^APP-[0-9]+$"})
    cfg["design"].update(design)
    return cfg


def run(args, cwd=None):
    r = subprocess.run([sys.executable, KC, *args], cwd=cwd, capture_output=True, text=True)
    return r.returncode, r.stdout


def sh(cmd, cwd):
    subprocess.run(cmd, cwd=cwd, shell=True, check=True, capture_output=True)


class Repo(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.repo = os.path.join(self.tmp, "repo")
        sh("git init -q --bare -b staging origin.git", self.tmp)
        sh("git init -q -b staging repo && cd repo && git config user.email t@t && git config user.name t "
           "&& git remote add origin ../origin.git", self.tmp)
        self.put("tests/a.test.ts", "it('one', () => {})\nit('two', () => {})\n")
        self.put("vitest.config.ts", "export default { coverage: { threshold: 80 } }\n")
        self.put("src/app.tsx", "export const A = () => null\n")
        self.put("kojo.json", json.dumps(kojo_json(), indent=2))
        sh("git add -A && git commit -qm init && git push -q origin staging && git checkout -q -b kojo/APP-1-x", self.repo)

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def put(self, path, text):
        p = os.path.join(self.repo, path)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)

    def commit(self):
        sh("git add -A && git commit -qm change", self.repo)

    def reset(self):
        sh("git reset -q --hard origin/staging && git clean -qfd", self.repo)

    def set_kojo(self, cfg, push=True):
        self.put("kojo.json", json.dumps(cfg, indent=2))
        if push:
            sh("git add -A && git commit -qm kojo && git push -q origin kojo/APP-1-x:staging && git fetch -q origin", self.repo)

    def assertFix(self, outp):
        self.assertIn("FIX:", outp, "every failing gate prints a FIX line (#30)")

    # ratchet (#4)
    def test_ratchet_clean_and_each_violation(self):
        self.put("src/app.tsx", "export const A = () => 1\n")
        self.commit()
        self.assertEqual(run(["ratchet"], self.repo)[0], 0)
        cases = [
            ("tests/a.test.ts", "it.skip('one', () => {})\nit('two', () => {})\n", "skip"),
            ("tests/a.test.ts", "it.only('one', () => {})\nit('two', () => {})\n", "skip"),
            ("src/app.tsx", "// @ts-ignore\nexport const A = () => null\n", "ts-ignore"),
            ("src/app.tsx", "// @ts-expect-error later\nexport const A = () => null\n", "ts-expect-error-no-ticket"),
            ("src/app.tsx", "/* eslint-disable */\nexport const A = () => null\n", "lint-disable"),
            ("tests/a.test.ts", "it('one', () => {})\n", "deleted-test-case"),
            ("vitest.config.ts", "export default { coverage: { threshold: 60 } }\n", "loosened-threshold"),
        ]
        for path, text, key in cases:
            self.reset()
            self.put(path, text)
            self.commit()
            code, outp = run(["ratchet"], self.repo)
            self.assertEqual(code, 21, key)
            self.assertIn(key, outp)
            self.assertFix(outp)
        self.reset()
        sh("git rm -q tests/a.test.ts", self.repo)
        self.commit()
        code, outp = run(["ratchet"], self.repo)
        self.assertEqual(code, 21)
        self.assertIn("deleted-test-file", outp)

    def test_ratchet_ticketed_expect_error_and_raised_threshold_pass(self):
        self.put("src/app.tsx", "// @ts-expect-error APP-9 upstream type bug\nexport const A = () => null\n")
        self.put("vitest.config.ts", "export default { coverage: { threshold: 90 } }\n")
        self.commit()
        self.assertEqual(run(["ratchet"], self.repo)[0], 0)

    def test_ratchet_baseline_never_gets_worse(self):
        cfg = kojo_json()
        code, outp = run(["ratchet"], self.repo)
        self.assertEqual(code, 0, outp)
        self.assertIn("ratchet.baseline in kojo.json is null", outp)
        cfg["ratchet"]["baseline"] = {"capturedAt": "2026-12-12T16:00:00+05:30", "commitSha": "a" * 40, "metrics": {},
                                      "counts": {"skippedTests": 0, "typeSuppressions": 0, "lintSuppressions": 0, "a11yViolations": 0, "guideBudgetViolations": 0}}
        self.set_kojo(cfg)
        self.assertEqual(run(["ratchet"], self.repo)[0], 0)
        sh("git commit -q --allow-empty -m base && git push -q origin kojo/APP-1-x:staging", self.repo)
        self.put("src/app.tsx", "// @ts-ignore\nexport const A = () => null\n")
        sh("git add -A && git commit -qm sneak && git push -q origin kojo/APP-1-x:staging && git fetch -q origin", self.repo)
        code, outp = run(["ratchet"], self.repo)
        self.assertEqual(code, 21, "a count above kojo.json ratchet.baseline fails even when the diff is clean")
        self.assertIn("baseline-typeSuppressions", outp)
        self.assertFix(outp)

    def test_gates_need_kojo_json(self):
        os.remove(os.path.join(self.repo, "kojo.json"))
        for args, code in ((["ratchet"], 21), (["scope", "--allowed", "src/**"], 15), (["tokens"], 19),
                           (["cap", "--station", "watch", "--state", os.path.join(self.tmp, "c.state")], 16)):
            got, outp = run(args, self.repo)
            self.assertEqual(got, code, args)
            self.assertIn("FIX:  run kojo-setup.sh --init", outp, args)
        os.makedirs(os.path.join(self.repo, ".kojo"))
        self.put(".kojo/design.json", "{}")
        code, outp = run(["tokens"], self.repo)
        self.assertEqual(code, 19)
        self.assertIn("old split files found: .kojo/design.json", outp)
        self.put("kojo.json", "{not json")
        code, outp = run(["ratchet"], self.repo)
        self.assertEqual(code, 21)
        self.assertIn("CONFIG unreadable", outp)

    def test_ratchet_respects_switches(self):
        cfg = kojo_json()
        cfg["ratchet"]["blockNewSkips"] = False
        self.set_kojo(cfg)
        self.put("tests/a.test.ts", "it('one', () => {})\nit('two', () => {})\nit.skip('three', () => {})\n")
        self.commit()
        code, outp = run(["ratchet"], self.repo)
        self.assertEqual(code, 0, "blockNewSkips false turns off only the skip rule: " + outp)
        self.put("src/app.tsx", "// @ts-ignore\nexport const A = () => null\n")
        self.commit()
        self.assertEqual(run(["ratchet"], self.repo)[0], 21)

    def test_cap_reads_kojo_json(self):
        cfg = kojo_json()
        cfg["signals"]["proactiveDailyCardCap"] = 1
        self.set_kojo(cfg, push=False)
        st = os.path.join(self.tmp, "cap.state")
        base = ["cap", "--station", "watch", "--state", st, "--date", "2026-12-12"]
        self.assertEqual(run(base + ["--record"], self.repo)[0], 0)
        code, outp = run(base, self.repo)
        self.assertEqual(code, 16)
        self.assertIn("1 of 1", outp)

    def test_branch_name_key_from_kojo_json(self):
        self.assertEqual(run(["branch-name", "kojo/APP-3-fix"], self.repo)[0], 0)
        code, outp = run(["branch-name", "kojo/OPS-3-fix"], self.repo)
        self.assertEqual(code, 1)
        self.assertIn("repo.issueKeyPattern", outp)

    # scope (#12, #29)
    def test_scope(self):
        spec = os.path.join(self.tmp, "spec.md")
        with open(spec, "w") as f:
            f.write("# Spec\n\n**Allowed paths:** \x60src/app.tsx\x60, \x60tests/\x60\n\n**Flags:** none\n")
        self.put("src/app.tsx", "export const A = () => 2\n")
        self.put("tests/b.test.ts", "it('b', () => {})\n")
        self.commit()
        self.assertEqual(run(["scope", "--spec", spec], self.repo)[0], 0)
        self.put("src/other.ts", "x\n")
        code, outp = run(["scope", "--spec", spec], self.repo)
        self.assertEqual(code, 15, "untracked file outside the allowed paths counts")
        self.assertIn("src/other.ts", outp)
        self.assertFix(outp)
        self.assertEqual(run(["scope", "--allowed", "src/**", "--allowed", "tests/**"], self.repo)[0], 0)
        code, outp = run(["scope"], self.repo)
        self.assertEqual(code, 15, "no allowed paths is unknown, never in scope")
        self.reset()
        self.put(".github/workflows/ci.yml", "on: push\n")
        self.commit()
        code, outp = run(["scope", "--allowed", "**"], self.repo)
        self.assertEqual(code, 15, "protected paths in kojo.json are never in scope, even when allowed")
        self.assertIn("protected file", outp)
        self.assertFix(outp)

    # tokens (D-038): generic core rules plus repo rules from kojo.json
    def test_tokens(self):
        self.put("DESIGN.md", "# Design\nSmall labels use text-[10px]. Brand fill bg-[#2f6b4f]. Card shadow shadow-[0_0_8px_rgba(0,0,0,0.03)].\n")
        cfg = kojo_json(allowedArbitraryValues=["min-h-[3.5rem]"], allowedColors=["#e9f1ec"],
                        warnPatterns=[{"id": "non-zinc", "pattern": "bg-gray-[0-9]+", "paths": ["**/*.tsx"], "message": "zinc is the neutral"}])
        cfg["docs"]["designGuide"] = "DESIGN.md"
        src = ["**/*.{ts,tsx,js,jsx}"]
        cfg["boundaries"]["forbiddenPatterns"] = [
            {"id": "framer-motion", "pattern": "from ['\"]framer-motion['\"]", "paths": src, "message": "import { motion } from 'motion/react'"},
            {"id": "legacy-ui-import", "pattern": "from ['\"]@/components/ui/", "paths": src, "message": "import from the UI package"}]
        self.set_kojo(cfg)
        ok = ('export const A = () => <div className="text-sm text-zinc-700 text-[10px] rounded-lg min-h-[3.5rem] bg-gray-100 '
              'focus-visible:ring-2 outline-none bg-[#2f6b4f] shadow-[0_0_8px_rgba(0,0,0,0.03)]" style={{ color: "#E9F1EC" }} />\n')
        self.put("src/app.tsx", ok)
        self.commit()
        code, outp = run(["tokens"], self.repo)
        self.assertEqual(code, 0, outp)
        self.assertIn("warn  src/app.tsx non-zinc", outp)
        bad = [
            ('<div className="bg-[#123456]" />', "arbitrary-value"),
            ('<div style={{ color: "#6366F1" }} />', "raw-color"),
            ('<div className="p-[13px]" />', "arbitrary-value"),
            ("import { motion } from 'framer-motion'", "framer-motion"),
            ("import { Button } from '@/components/ui/button'", "legacy-ui-import"),
            ('<div className="transition-all" />', "transition-all"),
            ('<button className="outline-none" />', "outline-without-focus"),
        ]
        for line, key in bad:
            self.reset()
            self.put("src/app.tsx", line + "\n")
            self.commit()
            code, outp = run(["tokens"], self.repo)
            self.assertEqual(code, 19, line)
            self.assertIn(key, outp)
            self.assertFix(outp)
        self.reset()
        self.put("src/app.tsx", "import { motion } from 'framer-motion'\n")
        cfg["boundaries"]["forbiddenPatterns"] = []
        self.put("kojo.json", json.dumps(cfg))
        self.commit()
        self.assertEqual(run(["tokens"], self.repo)[0], 0, "banned imports come only from the repo's config")
        self.reset()
        self.put("app/globals.css", ":root { --accent: 239 84% 67%; }\n")
        self.commit()
        code, outp = run(["tokens"], self.repo)
        self.assertEqual(code, 19)
        self.assertIn("token-without-design-doc", outp)
        self.put("DESIGN.md", "# Design\n| 2026-12-12 | accent token | why |\n")
        self.commit()
        self.assertEqual(run(["tokens"], self.repo)[0], 0)


class Pure(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def test_flaky_rate(self):
        self.assertEqual(run(["flaky", "--runs", "3", "--", "true"])[0], 0)
        code, outp = run(["flaky", "--runs", "4", "--", "false"])
        self.assertEqual(code, 22)
        self.assertIn("fail rate 4/4", outp)
        self.assertIn("FIX:", outp)
        counter = os.path.join(self.tmp, "n")
        cmd = "n=$(cat %s 2>/dev/null || echo 0); n=$((n+1)); echo $n > %s; [ $((n %% 2)) -eq 0 ]" % (counter, counter)
        code, outp = run(["flaky", "--runs", "6", "--", cmd])
        self.assertEqual(code, 22)
        self.assertIn("fail rate 3/6", outp)

    def test_cap(self):
        st = os.path.join(self.tmp, "cap.state")
        base = ["cap", "--station", "watch", "--cap", "3", "--state", st, "--date", "2026-12-12"]
        for _ in range(3):
            self.assertEqual(run(base + ["--record"])[0], 0)
        code, outp = run(base + ["--record"])
        self.assertEqual(code, 16)
        self.assertIn("FIX:", outp)
        self.assertEqual(run(base[:-2] + ["--date", "2026-12-13"])[0], 0, "a new day resets")
        self.assertEqual(run(["cap", "--station", "foreman", "--cap", "3", "--state", st, "--date", "2026-12-12"])[0], 0, "per station")

    def test_dryrun(self):
        st = os.path.join(self.tmp, "dry.state")
        rec = ["dryrun", "--state", st, "--record", "--human-fixes", "0", "--result", "PASS"]
        self.assertEqual(run(["dryrun", "--state", st])[0], 17)
        for i in range(4):
            self.assertEqual(run(rec + ["--card", "APP-%d" % i])[0], 17)
        self.assertEqual(run(rec + ["--card", "APP-4"])[0], 0)
        self.assertEqual(run(["dryrun", "--state", st, "--record", "--card", "APP-5", "--result", "PASS", "--human-fixes", "1"])[0], 17, "a human fix resets the streak")
        code, outp = run(["dryrun", "--state", st, "--record", "--card", "APP-6"])
        self.assertEqual(code, 17)
        self.assertIn("FIX:", outp)

    def test_unused(self):
        sd = os.path.join(self.tmp, "skills")
        for s in ("kojo-a", "kojo-b"):
            os.makedirs(os.path.join(sd, s))
            open(os.path.join(sd, s, "SKILL.md"), "w").write("x")
        log = os.path.join(self.tmp, "usage.jsonl")
        with open(log, "w") as f:
            f.write(json.dumps({"skill": "kojo-a", "ts": "2026-12-10T00:00:00Z"}) + "\n")
            f.write(json.dumps({"skill": "kojo-b", "ts": "2026-10-01T00:00:00Z"}) + "\n")
        code, outp = run(["unused", "--log", log, "--skills-dir", sd, "--now", "2026-12-12T00:00:00Z"])
        self.assertEqual(code, 18)
        self.assertIn("unused: kojo-b", outp)
        self.assertNotIn("unused: kojo-a", outp)
        self.assertEqual(run(["unused", "--log", os.path.join(self.tmp, "nope"), "--skills-dir", sd])[0], 3)

    def test_every_failure_prints_fix(self):
        bad = os.path.join(self.tmp, "b.md")
        open(bad, "w").write("x\n")
        for args in (["branch-name", "feature/x"], ["hash", "contract", bad], ["pr-body", bad], ["pr-body", "--docs", bad]):
            code, outp = run(args)
            self.assertNotEqual(code, 0, args)
            self.assertIn("FIX:", outp, args)


if __name__ == "__main__":
    unittest.main()
