#!/usr/bin/env python3
"""Tests for skills/kojo-setup/scripts/kojo-setup.sh (local steps only, no network)."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest

SETUP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "skills", "kojo-setup", "scripts", "kojo-setup.sh")


def run(cwd, *args):
    r = subprocess.run(["bash", SETUP, "--no-remote", *args], cwd=cwd, capture_output=True, text=True)
    return r.returncode, r.stdout, r.stderr


class Setup(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        subprocess.run(["git", "init", "-q"], cwd=self.tmp, check=True)
        with open(os.path.join(self.tmp, "AGENTS.md"), "w") as f:
            f.write("# Existing\nkeep me\n")

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def test_idempotent_and_safe_defaults(self):
        code, out, _ = run(self.tmp, "--team", "DESK")
        self.assertEqual(code, 0)
        self.assertNotIn("changes: 0", out)
        for _ in range(2):
            code, out, _ = run(self.tmp, "--team", "DESK")
            self.assertEqual(code, 0)
            self.assertTrue(out.strip().endswith("changes: 0"), out)
        cfg = json.load(open(os.path.join(self.tmp, ".kojo", "kojo.json")))
        self.assertFalse(cfg["autoMerge"])
        self.assertEqual(cfg["prTarget"], "staging")
        self.assertEqual(cfg["branchPattern"], "kojo/DESK-<id>-<slug>")
        self.assertEqual(cfg["caps"]["wipWaitingOnOwner"], 5)
        agents = open(os.path.join(self.tmp, "AGENTS.md")).read()
        self.assertTrue(agents.startswith("# Existing\nkeep me\n"))
        self.assertEqual(agents.count("<!-- kojo:begin -->"), 1)
        self.assertNotIn("\u2014", agents)

    def test_dry_run_writes_nothing(self):
        code, out, _ = run(self.tmp, "--team", "DESK", "--dry-run")
        self.assertEqual(code, 0)
        self.assertFalse(os.path.exists(os.path.join(self.tmp, ".kojo")))

    def test_rejects_unsafe_inputs(self):
        for args in (["--team", 'bad"x'], ["--team", "desk"], ["--owner", "a b"], ["--base", "x;rm"]):
            self.assertEqual(run(self.tmp, *args)[0], 2, args)

    def test_keeps_owner_edited_config(self):
        run(self.tmp, "--team", "DESK")
        p = os.path.join(self.tmp, ".kojo", "kojo.json")
        with open(p, "a") as f:
            f.write(" ")
        _, out, _ = run(self.tmp, "--team", "DESK")
        self.assertIn("kept", out)


if __name__ == "__main__":
    unittest.main()
