#!/usr/bin/env python3
"""Tests for kojo-check.py config and detect (v2.1.0): one kojo.json at the repo root, one schema.

The validator itself (scripts/kojo_config.py) also ships standalone as validate_config.py with
its full suite; these tests pin the plugin wiring. Standard library only.
"""
import copy
import glob
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
PLUGIN = os.path.normpath(os.path.join(HERE, "..", ".."))
KC = os.path.join(PLUGIN, "scripts", "kojo-check.py")
SCHEMAS = os.path.join(PLUGIN, "schemas")
sys.path.insert(0, os.path.join(PLUGIN, "scripts"))
import kojo_config  # noqa: E402


def load(name):
    with open(os.path.join(SCHEMAS, name)) as f:
        return json.load(f)


def run(args, cwd=None):
    r = subprocess.run([sys.executable, KC, *args], cwd=cwd, capture_output=True, text=True)
    return r.returncode, r.stdout


def write(cfg, d):
    p = os.path.join(d, "kojo.json")
    with open(p, "w") as f:
        json.dump(cfg, f)
    return p


# company, person and tracker-key names the plugin must never carry (built so this file stays clean too)
AGNOSTIC = "(?i)" + "|".join(["qui" + "vly", "mu" + "kul", r"\bde" + "sk-"])


def fix_after_every_error(text):
    lines = text.splitlines()
    return all(i + 1 < len(lines) and lines[i + 1].startswith("FIX: ")
               for i, l in enumerate(lines) if l.startswith(("ERROR ", "WARN ")))


class Config(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def test_shipped_files(self):
        self.assertEqual(sorted(os.listdir(SCHEMAS)), ["ONBOARDING-STANDARD.md", "kojo.schema.json", "starter.kojo.json"])
        self.assertEqual(os.path.normpath(kojo_config.DEFAULT_SCHEMA), os.path.join(SCHEMAS, "kojo.schema.json"))
        s = load("kojo.schema.json")
        self.assertIs(s["properties"]["repo"]["properties"]["allowAutoMerge"]["const"], False)
        self.assertEqual(s["properties"]["boundaries"]["properties"]["protectedPaths"]["contains"], {"const": "kojo.json"})
        self.assertIn("1.1.0", s["properties"]["schemaVersion"]["enum"])

    def test_starter_valid(self):
        code, out = run(["config", os.path.join(SCHEMAS, "starter.kojo.json")])
        self.assertEqual(code, 0, out)

    def test_models_warm_cache_and_bundle_cap(self):
        base = load("starter.kojo.json")
        env = lambda **o: {"adapters": {"environment": {"kind": "custom", "command": "x", "options": o}}}
        good = [{"schemaVersion": v} for v in ("1.0.0", "1.1.0", "2.0.0")] + [{"planning": {"maxInitiativePrs": 1}}]
        good.append(env(warmSnapshotId="s:1", cacheKey="k", cachePaths=["target"], preWarmCommand="make deps", fallbackToColdBoot=False))
        bad = [env(cachePaths=["../x"]), env(preWarmCommand="git push"), env(cacheKey="a b"), {"planning": {"maxInitiativePrs": 5}},
               {"review": {"parallelReviewWithCi": "yes"}}, {"stations": {"maker": {"maxParallelMakers": 11}}}]
        for m in ("gemini-3-pro", "Gemini-2.5-Pro", "gemini-4-hydrogen", "gemini-4-argon", "x/Fable-5"):
            bad += [{"stations": {"critic": e}} for e in ({"model": m}, {"fallback": [m]}, {"advisoryModel": m}, {"subagentModels": [m]},
                                                          {"routing": {"complexUi": m}}, {"routing": {"fastScoped": ["ok", m]}})]
        legacy = {k: v for k, v in base.items() if k not in ("stations", "review", "planning")}
        for code, start, changes in ((0, base, good), (0, legacy, good), (1, base, bad)):
            for change in changes:
                got, out = run(["config", write(dict(start, **change), self.d)])
                self.assertEqual((got, "FIX: " in out), (code, code == 1), "%s %s" % (change, out))

    def test_default_path_is_repo_root_kojo_json(self):
        subprocess.run(["git", "init", "-q"], cwd=self.d, check=True)
        os.makedirs(os.path.join(self.d, "sub"))
        code, out = run(["config"], os.path.join(self.d, "sub"))
        self.assertEqual(code, 2)
        self.assertIn("FIX: run kojo-setup.sh --init", out)
        write(load("starter.kojo.json"), self.d)
        code, out = run(["config"], os.path.join(self.d, "sub"))
        self.assertEqual(code, 0, out)

    def test_every_error_has_a_fix(self):
        bad = load("starter.kojo.json")
        bad["repo"]["allowAutoMerge"] = True
        bad["repo"]["maxWipPrs"] = 9
        bad["repo"]["autoMerge"] = False
        bad["commands"]["build"] = "npm run build && git push origin staging"
        bad["design"]["allowedColors"] = ["blue"]
        bad["boundaries"]["protectedPaths"] = [".github/**"]
        code, out = run(["config", write(bad, self.d)])
        self.assertEqual(code, 1, out)
        for needle in ("INVARIANT violated", "maxWipPrs", "Did you mean", "git push or tag", "allowedColors", "kojo.json"):
            self.assertIn(needle, out)
        self.assertTrue(fix_after_every_error(out), out)

    def test_repo_root_checks_paths_and_baseline(self):
        cfg = load("starter.kojo.json")
        p = write(cfg, self.d)
        code, out = run(["config", "--repo-root", self.d])
        self.assertEqual(code, 1, out)
        self.assertIn("FIX: run: kojo-setup.sh --baseline", out)
        self.assertIn("agent guide", out)
        self.assertTrue(fix_after_every_error(out), out)
        for rel in ("AGENTS.md", "docs/decisions/README.md", "docs/decisions/platform-limits.md", "quality.md"):
            os.makedirs(os.path.dirname(os.path.join(self.d, rel)) or self.d, exist_ok=True)
            open(os.path.join(self.d, rel), "w").close()
        cfg["ratchet"]["baseline"] = {"capturedAt": "2026-12-12T21:00:00+05:30", "commitSha": "b" * 40, "metrics": {},
                                      "counts": {"skippedTests": 1, "typeSuppressions": 0, "lintSuppressions": 0, "a11yViolations": 0, "guideBudgetViolations": 0}}
        write(cfg, self.d)
        code, out = run(["config", p, "--repo-root", self.d])
        self.assertEqual(code, 0, out)
        self.assertIn("paths checked", out)

    def test_print_effective_fills_defaults(self):
        cfg = load("starter.kojo.json")
        cfg["repo"].pop("maxSliceLines")
        code, out = run(["config", write(cfg, self.d), "--print-effective"])
        self.assertEqual(code, 0, out)
        eff = json.loads(out[out.index("{"):])
        self.assertEqual(eff["repo"]["maxSliceLines"], 1000)

    def test_context_is_pointer_only(self):
        cfg = load("starter.kojo.json")
        cfg["schemaVersion"] = "1.1.0"
        self.assertEqual(run(["config", write(cfg, self.d)])[0], 0, "no context")
        del cfg["docs"]
        ok = {"path": "docs/rules.md"}
        for good in ([], [ok], [dict(ok, required=True), {"path": "docs/adr"}]):
            code, out = run(["config", write(dict(cfg, context={"sources": good}), self.d)])
            self.assertEqual(code, 0, out)
        bad = [{"sources": [s]} for s in (dict(ok, text="be nice"), dict(ok, id="x"), dict(ok, required="yes"), {"required": True},
                                          {"path": "/etc/passwd"}, {"path": "../x.md"}, {"path": "docs/../../x.md"})]
        for ctx in bad + [{"sources": [ok], "text": "be nice"}]:
            code, out = run(["config", write(dict(cfg, context=ctx), self.d)])
            self.assertEqual(code, 1, ctx)
            self.assertIn("ERROR $.context", out)
            self.assertTrue(fix_after_every_error(out), out)

    def test_context_tracks_paths(self):
        cfg = load("starter.kojo.json")
        cfg["schemaVersion"] = "1.1.0"

        def check(tracks):
            ctx = {"sources": [{"path": "docs/rules.md", "tracksPaths": tracks}]}
            return run(["config", write(dict(cfg, context=ctx), self.d)])
        for good in ([], ["src/**/*.{rs,ts}", "docs/", "a[bc]?.md"]):
            code, out = check(good)
            self.assertEqual(code, 0, out)
        bad = [["src/**", g] for g in ("src/{a", "src/[a", "src/**x", "a//b", "!src", "/etc", "../x", "")]
        for tracks in bad + ["src/**", [1]]:
            code, out = check(tracks)
            self.assertEqual(code, 1, tracks)
            self.assertIn("ERROR $.context.sources[0].tracksPaths", out)
            self.assertTrue(fix_after_every_error(out), out)

    def test_unreadable_json(self):
        p = os.path.join(self.d, "kojo.json")
        with open(p, "w") as f:
            f.write("{ trailing, }")
        code, out = run(["config", p])
        self.assertEqual(code, 1)
        self.assertIn("FIX: fix the JSON syntax", out)


class Detect(unittest.TestCase):
    def test_detect_is_valid_deterministic_and_read_only(self):
        with tempfile.TemporaryDirectory() as d:
            subprocess.run("git init -q -b staging && git remote add origin git@github.com:acme/shop.git", cwd=d, shell=True, check=True)
            with open(os.path.join(d, "package.json"), "w") as f:
                json.dump({"scripts": {"lint": "eslint .", "test": "jest"}}, f)
            open(os.path.join(d, "yarn.lock"), "w").close()
            before = sorted(os.listdir(d))
            c1, o1 = run(["detect", "--repo-root", d, "--team", "SHOP"])
            c2, o2 = run(["detect", "--repo-root", d, "--team", "SHOP"])
            self.assertEqual((c1, c2), (0, 0))
            self.assertEqual(o1, o2, "deterministic: no timestamps, so --init reruns are idempotent")
            self.assertEqual(sorted(os.listdir(d)), before, "detect writes nothing")
            cfg = json.loads(o1)
            self.assertEqual(cfg["repo"]["name"], "acme/shop")
            self.assertEqual(cfg["repo"]["ownerHandle"], "acme")
            self.assertEqual(cfg["repo"]["issueKeyPattern"], "^SHOP-[0-9]+$")
            self.assertEqual(cfg["commands"]["lint"], "yarn run lint")
            self.assertIsNone(cfg["commands"]["typecheck"])
            p = write(cfg, d)
            self.assertEqual(run(["config", p])[0], 0)
            code, out = run(["detect", "--repo-root", d, "--team", "SHOP", "--diff", p])
            self.assertEqual(code, 0, out)
            cfg["repo"]["maxWipPrs"] = 2
            write(cfg, d)
            code, out = run(["detect", "--repo-root", d, "--team", "SHOP", "--diff", p])
            self.assertEqual(code, 1)
            self.assertIn('+    "maxWipPrs": 5', out)


class Hygiene(unittest.TestCase):
    def test_portable_and_clean(self):
        files = glob.glob(os.path.join(SCHEMAS, "*")) + [os.path.join(PLUGIN, "scripts", "kojo_config.py")]
        for p in files:
            with open(p, encoding="utf-8") as f:
                t = f.read()
            self.assertNotIn("\u2014", t, p)
            self.assertIsNone(re.search(AGNOSTIC, t), p)
            self.assertNotIn(".kojo/", t, "%s: one file only, no .kojo folder" % p)


if __name__ == "__main__":
    unittest.main()
