#!/usr/bin/env python3
"""Tests for kojo-install.py. Runs a copy of the plugin in a temp folder; never installs on the box."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

PLUGIN = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))


class Install(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.plugin = os.path.join(self.tmp, "plugin")
        for sub in ("skills", "harness", "scripts"):
            shutil.copytree(os.path.join(PLUGIN, sub), os.path.join(self.plugin, sub),
                            ignore=shutil.ignore_patterns("__pycache__", "tests"))
        shutil.copy(os.path.join(PLUGIN, "skills.lock.json"), self.plugin)
        self.target = os.path.join(self.tmp, "target")

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def run_i(self, *args):
        env = dict(os.environ, HOME=os.path.join(self.tmp, "home"))
        r = subprocess.run([sys.executable, os.path.join(self.plugin, "scripts", "kojo-install.py"), *args],
                           capture_output=True, text=True, env=env)
        return r.returncode, r.stdout

    def read(self, *p):
        with open(os.path.join(self.target, *p), encoding="utf-8") as f:
            return f.read()

    def test_verify_and_drift(self):
        self.assertEqual(self.run_i("--verify")[0], 0)
        with open(os.path.join(self.plugin, "skills", "kojo-build", "SKILL.md"), "a") as f:
            f.write("\ninjected line\n")
        code, out = self.run_i("--verify")
        self.assertEqual(code, 4)
        self.assertIn("kojo-build", out)
        self.assertIn("FIX:", out)
        self.assertEqual(self.run_i("--harness", "claude", "--target", self.target)[0], 4, "drift blocks install")
        self.assertFalse(os.path.exists(self.target))

    def test_claude_install_adds_controls_only_to_the_copy(self):
        self.assertEqual(self.run_i("--harness", "claude", "--target", self.target)[0], 0)
        review = self.read("kojo-review", "SKILL.md")
        self.assertIn("context: fork", review)
        self.assertIn("allowed-tools: Read Grep Glob Bash", review)
        self.assertIn("disable-model-invocation: true", self.read("kojo-setup", "SKILL.md"))
        with open(os.path.join(PLUGIN, "skills", "kojo-review", "SKILL.md"), encoding="utf-8") as f:
            self.assertNotIn("allowed-tools", f.read(), "source stays pure agentskills.io")
        manifest = json.loads(self.read(".kojo-installed.json"))
        self.assertEqual(len(manifest["skills"]), 19)
        self.assertEqual(self.run_i("--harness", "claude", "--target", self.target)[0], 0, "reinstall is idempotent")

    def test_codex_and_grok(self):
        t = self.target
        self.assertEqual(self.run_i("--harness", "codex", "--target", t)[0], 0)
        self.assertIn("allow_implicit_invocation: false", self.read("kojo-setup", "agents", "openai.yaml"))
        self.assertIn("sandbox: read-only", self.read("kojo-review", "agents", "openai.yaml"))
        shutil.rmtree(t)
        self.assertEqual(self.run_i("--harness", "grok", "--target", t)[0], 0)
        self.assertIn("fresh_context: true", self.read("kojo-witness-proof", "kojo-harness.yaml"))
        self.assertIn("invocation: owner", self.read("kojo-setup", "kojo-harness.yaml"))

    def test_refuses_foreign_folder_and_dry_run_writes_nothing(self):
        os.makedirs(os.path.join(self.target, "kojo-build"))
        code, out = self.run_i("--harness", "grok", "--target", self.target)
        self.assertEqual(code, 5)
        self.assertIn("FIX:", out)
        shutil.rmtree(self.target)
        code, out = self.run_i("--harness", "claude", "--target", self.target, "--dry-run")
        self.assertEqual(code, 0)
        self.assertIn("would install kojo-build", out)
        self.assertFalse(os.path.exists(self.target))

    def test_default_target_is_agents_skills(self):
        code, out = self.run_i("--harness", "codex", "--dry-run")
        self.assertEqual(code, 0)
        self.assertIn(os.path.join(self.tmp, "home", ".agents", "skills", "kojo-build"), out)


if __name__ == "__main__":
    unittest.main()
