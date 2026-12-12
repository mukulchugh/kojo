#!/usr/bin/env python3
"""Tests for the v2.0.0 kojo-check gates (D-037, D-038). Standard library only."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
KC = os.path.join(HERE, "..", "kojo-check.py")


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
        base = os.path.join(self.repo, ".kojo", "ratchet-baseline.json")
        self.assertEqual(run(["ratchet", "--write-baseline", base], self.repo)[0], 0)
        counts = json.load(open(base))["counts"]
        self.assertEqual(counts["skip"], 0)
        with open(base, "w") as f:
            json.dump({"counts": {"skip": 0, "ts-ignore": 0, "lint-disable": 0}}, f)
        self.put("src/app.tsx", "// @ts-ignore\nexport const A = () => null\n")
        self.commit()
        code, outp = run(["ratchet", "--baseline", base], self.repo)
        self.assertEqual(code, 21)
        self.assertIn("baseline-ts-ignore", outp)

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

    # tokens (D-038): generic core rules plus repo rules from .kojo/design.json
    def test_tokens(self):
        self.put("DESIGN.md", "# Design\nSmall labels use text-[10px]. Brand fill bg-[#2f6b4f]. Card shadow shadow-[0_0_8px_rgba(0,0,0,0.03)].\n")
        self.put(".kojo/design.json", json.dumps({"bannedImports": [
            {"key": "framer-motion", "pattern": "from ['\"]framer-motion['\"]", "fix": "import { motion } from 'motion/react'"},
            {"key": "legacy-ui-import", "pattern": "from ['\"]@/components/ui/", "fix": "import from the UI package"}]}))
        sh("git add -A && git commit -qm design && git push -q origin kojo/APP-1-x:staging", self.repo)
        sh("git fetch -q origin", self.repo)
        ok = ('export const A = () => <div className="text-sm text-zinc-700 text-[10px] rounded-lg '
              'focus-visible:ring-2 outline-none bg-[#2f6b4f] shadow-[0_0_8px_rgba(0,0,0,0.03)]" />\n')
        self.put("src/app.tsx", ok)
        self.commit()
        code, outp = run(["tokens"], self.repo)
        self.assertEqual(code, 0, outp)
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
        os.remove(os.path.join(self.repo, ".kojo", "design.json"))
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
