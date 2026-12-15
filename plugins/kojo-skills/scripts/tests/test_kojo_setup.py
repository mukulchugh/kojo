#!/usr/bin/env python3
"""Tests for skills/kojo-setup/scripts/kojo-setup.sh v2.1.0 (local steps only, no network)."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SETUP = os.path.join(HERE, "..", "..", "skills", "kojo-setup", "scripts", "kojo-setup.sh")
KC = os.path.join(HERE, "..", "kojo-check.py")


def run(cwd, *args):
    env = dict(os.environ)
    env.pop("KOJO_PLUGIN_ROOT", None)
    env.pop("CLAUDE_PLUGIN_ROOT", None)
    r = subprocess.run(["bash", SETUP, "--no-remote", *args], cwd=cwd, capture_output=True, text=True, env=env)
    return r.returncode, r.stdout, r.stderr


def sh(cmd, cwd):
    subprocess.run(cmd, cwd=cwd, shell=True, check=True, capture_output=True)


def valid(path, root=None):
    args = [sys.executable, KC, "config", path] + (["--repo-root", root] if root else [])
    r = subprocess.run(args, capture_output=True, text=True)
    return r.returncode, r.stdout


class Setup(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        sh("git init -q -b staging && git config user.email t@t && git config user.name t", self.tmp)
        self.put("AGENTS.md", "# Existing\nkeep me\n")

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def put(self, rel, text):
        p = os.path.join(self.tmp, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)

    def cfg(self):
        with open(os.path.join(self.tmp, "kojo.json")) as f:
            return json.load(f)

    def test_full_run_idempotent_and_safe_defaults(self):
        code, out, _ = run(self.tmp, "--team", "APP")
        self.assertEqual(code, 0, out)
        self.assertNotIn("changes: 0", out)
        for _ in range(2):
            code, out, _ = run(self.tmp, "--team", "APP")
            self.assertEqual(code, 0)
            self.assertTrue(out.strip().endswith("changes: 0"), out)
        cfg = self.cfg()
        self.assertIs(cfg["repo"]["allowAutoMerge"], False)
        self.assertEqual(cfg["repo"]["defaultBaseBranch"], "staging")
        self.assertEqual(cfg["repo"]["issueKeyPattern"], "^APP-[0-9]+$")
        self.assertEqual(cfg["repo"]["maxWipPrs"], 5)
        self.assertIn("kojo.json", cfg["boundaries"]["protectedPaths"])
        self.assertFalse(os.path.exists(os.path.join(self.tmp, ".kojo")), "one file only, no .kojo folder")
        agents = open(os.path.join(self.tmp, "AGENTS.md")).read()
        self.assertTrue(agents.startswith("# Existing\nkeep me\n"))
        self.assertEqual(agents.count("<!-- kojo:begin -->"), 1)
        self.assertIn("kojo/APP-<id>-<slug>", agents)
        self.assertNotIn("\u2014", agents + open(os.path.join(self.tmp, "kojo.json")).read())

    def test_init_fresh_detects_stack_and_validates(self):
        self.put("package.json", json.dumps({"scripts": {"typecheck": "tsc", "lint": "eslint .", "test": "vitest", "build": "next build"},
                                             "workspaces": ["apps/*", "packages/*"]}))
        self.put("tsconfig.json", "{}")
        self.put("pnpm-lock.yaml", "")
        self.put("DESIGN.md", "# Design\n")
        self.put("docs/decisions/README.md", "# Decisions\n")
        self.put("app/globals.css", ":root{} .dark{}\n")
        self.put("db/migrations/001.sql", "select 1;\n")
        sh("git add -A && git commit -qm init", self.tmp)
        code, out, _ = run(self.tmp, "--init", "--team", "APP")
        self.assertEqual(code, 0, out)
        self.assertIn("wrote   kojo.json", out)
        self.assertTrue(out.strip().endswith("changes: 1"), out)
        self.assertNotIn("<!-- kojo:begin -->", open(os.path.join(self.tmp, "AGENTS.md")).read(), "--init writes only kojo.json")
        cfg = self.cfg()
        c = cfg["commands"]
        self.assertEqual((c["install"], c["typecheck"], c["lint"], c["unitTest"], c["build"]),
                         ("pnpm install", "pnpm run typecheck", "pnpm run lint", "pnpm run test", "pnpm run build"))
        self.assertIsNone(c["e2eTest"], "never invent a command")
        self.assertEqual(cfg["repo"]["stack"], {"languages": ["typescript"], "packageManager": "pnpm", "monorepo": True, "workspaceGlobs": ["apps/*", "packages/*"]})
        self.assertEqual(cfg["docs"]["designGuide"], "DESIGN.md")
        self.assertEqual(cfg["docs"]["decisionsIndex"], "docs/decisions/README.md")
        self.assertEqual(cfg["design"]["tokenSourcePaths"], ["app/globals.css"])
        self.assertEqual(cfg["design"]["themes"], ["light", "dark"])
        self.assertIn("db/migrations/**", cfg["boundaries"]["protectedPaths"])
        self.assertIsNone(cfg["ratchet"]["baseline"])
        self.assertEqual(valid(os.path.join(self.tmp, "kojo.json"))[0], 0)

    def test_init_other_stacks(self):
        for files, lang, unit in (({"go.mod": "module x\n"}, "go", "go test ./..."),
                                  ({"Cargo.toml": "[package]\n"}, "rust", "cargo test"),
                                  ({"pyproject.toml": "[tool.pytest.ini_options]\n[tool.ruff]\n", "uv.lock": ""}, "python", "uv run pytest")):
            with self.subTest(lang=lang):
                d = tempfile.mkdtemp()
                try:
                    sh("git init -q -b main", d)
                    for rel, text in files.items():
                        with open(os.path.join(d, rel), "w") as f:
                            f.write(text)
                    code, out, _ = run(d, "--init", "--team", "APP")
                    self.assertEqual(code, 0, out)
                    cfg = json.load(open(os.path.join(d, "kojo.json")))
                    self.assertEqual(cfg["repo"]["stack"]["languages"], [lang])
                    self.assertEqual(cfg["commands"]["unitTest"], unit)
                    self.assertEqual(cfg["repo"]["defaultBaseBranch"], "main", "no staging yet: the git default branch")
                    self.assertEqual(valid(os.path.join(d, "kojo.json"))[0], 0)
                finally:
                    shutil.rmtree(d)

    def test_init_idempotent_rerun(self):
        run(self.tmp, "--init", "--team", "APP")
        before = open(os.path.join(self.tmp, "kojo.json")).read()
        for _ in range(2):
            code, out, _ = run(self.tmp, "--init", "--team", "APP")
            self.assertEqual(code, 0)
            self.assertIn("ok      kojo.json (unchanged)", out)
            self.assertTrue(out.strip().endswith("changes: 0"), out)
        self.assertEqual(open(os.path.join(self.tmp, "kojo.json")).read(), before)

    def test_init_never_overwrites_existing_file(self):
        run(self.tmp, "--init", "--team", "APP")
        cfg = self.cfg()
        cfg["repo"]["maxWipPrs"] = 3
        cfg["commands"]["lint"] = "make lint"
        text = json.dumps(cfg, indent=4) + "\n"
        with open(os.path.join(self.tmp, "kojo.json"), "w") as f:
            f.write(text)
        self.put("go.mod", "module x\n")
        code, out, _ = run(self.tmp, "--init", "--team", "APP")
        self.assertEqual(code, 0)
        self.assertIn("kept    kojo.json (exists, never overwritten)", out)
        self.assertIn('-    "maxWipPrs": 3', out, "prints the proposed diff")
        self.assertIn('+    "lint": "go vet ./..."', out)
        self.assertTrue(out.strip().endswith("changes: 0"), out)
        self.assertEqual(open(os.path.join(self.tmp, "kojo.json")).read(), text, "byte-identical")
        code, out, _ = run(self.tmp, "--team", "APP")
        self.assertEqual(open(os.path.join(self.tmp, "kojo.json")).read(), text, "the full run never overwrites either")

    def test_baseline_updates_only_ratchet_baseline(self):
        self.put("src/a.ts", "// @ts-ignore\nconst a = 1\n// @ts-expect-error APP-1 x\n/* eslint-disable */\n")
        self.put("src/a.test.ts", "it.skip('x', () => {})\ntest.only('y', () => {})\n")
        self.put("notes.md", "it.skip( in docs does not count\n")
        code, out, _ = run(self.tmp, "--baseline")
        self.assertEqual(code, 1, "no kojo.json yet")
        self.assertIn("FIX: run kojo-setup.sh --init", out)
        run(self.tmp, "--init", "--team", "APP")
        sh("git add -A && git commit -qm init", self.tmp)
        before = self.cfg()
        code, out, _ = run(self.tmp, "--baseline")
        self.assertEqual(code, 0, out)
        self.assertTrue(out.strip().endswith("changes: 1"), out)
        after = self.cfg()
        b = after["ratchet"]["baseline"]
        self.assertEqual(b["counts"], {"skippedTests": 2, "typeSuppressions": 2, "lintSuppressions": 1,
                                       "a11yViolations": 0, "guideBudgetViolations": 0})
        sha = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.tmp, capture_output=True, text=True).stdout.strip()
        self.assertEqual(b["commitSha"], sha)
        self.assertRegex(b["capturedAt"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\+05:30$")
        self.assertIn("a11yViolations: commands.a11yTest is null, recorded 0", out, "says what it did not measure")
        after["ratchet"]["baseline"] = None
        self.assertEqual(after, before, "no other key changed")
        self.assertEqual(list(self.cfg().keys()), list(before.keys()), "key order kept")
        code, out, _ = run(self.tmp, "--baseline")
        self.assertTrue(out.strip().endswith("changes: 0"), out)
        self.put("kojo.json", json.dumps(self.cfg(), indent=2))
        sh("git add -A && git commit -qm baseline", self.tmp)
        code, outp = valid(os.path.join(self.tmp, "kojo.json"))
        self.assertEqual(code, 0, outp)

    def test_baseline_runs_guide_budget_command(self):
        run(self.tmp, "--init", "--team", "APP")
        cfg = self.cfg()
        cfg["docs"]["guideBudgetCommand"] = "echo 'violation: AGENTS.md over budget'; echo 'violation: x'; exit 1"
        self.put("kojo.json", json.dumps(cfg, indent=2))
        sh("git add -A && git commit -qm init", self.tmp)
        code, out, _ = run(self.tmp, "--baseline")
        self.assertEqual(code, 0, out)
        self.assertEqual(self.cfg()["ratchet"]["baseline"]["counts"]["guideBudgetViolations"], 2)
        code, out, _ = run(self.tmp, "--baseline", "--no-run")
        self.assertIn("not run (--no-run), kept previous 2", out)
        self.assertEqual(self.cfg()["ratchet"]["baseline"]["counts"]["guideBudgetViolations"], 2, "an unmeasured count never drops to 0")

    def test_baseline_refuses_invalid_config(self):
        self.put("kojo.json", json.dumps({"schemaVersion": "1.1.0", "repo": {"allowAutoMerge": True}}))
        sh("git add -A && git commit -qm init", self.tmp)
        code, out, _ = run(self.tmp, "--baseline")
        self.assertEqual(code, 1)
        self.assertIn("allowAutoMerge", out)
        self.assertIn("FIX:", out)

    def test_dry_run_writes_nothing(self):
        for args in (["--team", "APP", "--dry-run"], ["--init", "--team", "APP", "--dry-run"]):
            code, out, _ = run(self.tmp, *args)
            self.assertEqual(code, 0, out)
            self.assertFalse(os.path.exists(os.path.join(self.tmp, "kojo.json")), args)

    def test_rejects_unsafe_inputs_and_force(self):
        for args in (["--team", 'bad"x'], ["--team", "desk"], ["--owner", "a b"], ["--base", "x;rm"], ["--force"]):
            self.assertEqual(run(self.tmp, *args)[0], 2, args)

    def test_init_with_no_team_key_exits_2_and_writes_nothing(self):
        code, out, err = run(self.tmp, "--init")
        self.assertEqual(code, 2, out + err)
        self.assertIn("no team key", err)
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "kojo.json")))

    def test_notes_old_split_files(self):
        self.put(".kojo/design.json", "{}")
        code, out, _ = run(self.tmp, "--init", "--team", "APP")
        self.assertIn("old split file .kojo/design.json", out)
        self.assertTrue(os.path.isfile(os.path.join(self.tmp, ".kojo", "design.json")), "never deletes owner files")


if __name__ == "__main__":
    unittest.main()
