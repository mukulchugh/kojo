"""The drift gates of kojo-check.py, run as a user runs them: exit code and FIX lines."""
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

CHECK = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "kojo-check.py")
GOOD = """## Matrix
| Requirement | Summary | Owner card |
|---|---|---|
| R1 | one | KJO-1 |
| R2 | two | `KJO-2` |
## Parent-Design Comparison
| Design area | Status | Card citation |
|---|---|---|
| Gates | same | |
| Docs | narrower | KJO-2 |
## Non-goals
- Auto-merge, permanently.
- No follow-ups.
## Tracked deferrals
- Docs are a follow-up
  tracked in `KJO-2`.
"""


class DriftGates(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.dir)
        self.write("lib.py", "def old():\n    pass\n")
        for args in (["init", "-q", "-b", "main"], ["add", "."], ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "x"]):
            subprocess.run(["git", *args], cwd=self.dir, check=True)

    def write(self, name, text):
        os.makedirs(os.path.dirname(os.path.join(self.dir, name)), exist_ok=True)
        with open(os.path.join(self.dir, name), "w", encoding="utf-8") as f:
            f.write(text)

    def expect(self, code, *args, names=""):
        r = subprocess.run([sys.executable, CHECK, *args], cwd=self.dir, capture_output=True, text=True)
        self.assertEqual(r.returncode, code, r.stdout + r.stderr)
        self.assertEqual("FIX:" in r.stdout, code != 0, r.stdout)
        self.assertIn(names, r.stdout)

    def spec(self, code, gate, *swaps):
        self.expect(0, *gate, self.write("spec.md", GOOD) or "spec.md")
        for old, new in swaps:
            with self.subTest(new=new):
                self.assertIn(old, GOOD)
                self.write("spec.md", GOOD.replace(old, new))
                self.expect(code, *gate, "spec.md")
        self.expect(code, *gate, "missing.md")

    def test_trace(self):
        self.spec(23, ["trace"], ("| KJO-1 |", "| TBD |"), ("| KJO-1 |", "| |"), ("| KJO-1 |", "| none |"), ("| KJO-1 |", "| UTF-8 |"),
                  ("| R2 |", "| R1 |"), ("| R2 |", "| R3 |"), ("| Requirement |", "| Thing |"))

    def test_parent_diff(self):
        self.spec(24, ["parent-diff"], ("| same |", "| contradicts |"), ("| same |", "| |"), ("| narrower | KJO-2 |", "| narrower | |"), ("| Status |", "| State |"))

    def test_deferrals(self):
        self.spec(25, ["deferrals"], ("tracked in `KJO-2`", "soon"), ("permanently", "added later"), ("## Matrix\n", "The rest is deferred.\n\n"), ("- Docs are a follow-up", "- Metrics\n- Docs"))

    def test_callers(self):
        run = ["callers", "--base", "main"]
        self.expect(0, *run)
        self.expect(26, "callers", "--base", "nope")
        for name, text, use in (("lib.py", "def old():\n    pass\ndef emit():\n    pass\n", "import lib\nlib.emit()\n"),
                                ("a.rs", "pub fn emit() {}\n#[cfg(test)]\nmod t {\n    fn x() { emit() }\n}\n", "use a::emit;\nfn main() { emit() }\n"),
                                ("a.ts", "export const emit = 1;\n", "import { emit } from './a';\nemit;\n")):
            with self.subTest(name):
                self.write(name, text)
                self.write("tests/use" + name[-3:], use)
                self.write("live" + name[-3:], use.splitlines()[0] + "\n")
                self.expect(26, *run, names="emit has no live caller")
                self.write("live" + name[-3:], use)
                self.expect(0, *run)
        for text, gap in (("{ foo, bar }", "bar"), ("{\n  foo,\n  bar, // x\n}", "bar"), ("{ foo as baz }", "baz")):
            self.write("a.ts", "function foo() {}\nconst bar = 1;\nexport %s;\n" % text)
            for code, names in ((26, "foo"), (0, "foo, " + gap)):
                self.write("live.ts", "import { %s } from './a';\nrun(%s);\n" % (names, names))
                self.expect(code, *run, names="a.ts: %s has no live caller" % gap if code else "")
        self.write("b.py", "# wired by KJO-2\ndef later():\n    pass\n")
        self.expect(0, *run)
        self.write("lib.py", "")
        self.write("b.py", "def old():\n    pass\n")
        self.expect(26, *run, names="b.py: old has no live caller")
        self.write("index.ts", "export { extra } from './extra';\n")
        self.expect(26, *run, names="index.ts: extra has no live caller")

    def test_pre_push(self):
        self.spec(23, ["pre-push", "--base", "main", "--spec"], ("| KJO-1 |", "| TBD |"))
        self.expect(0, "pre-push", "--base", "main")
        for code, old, new in ((24, "| same |", "| contradicts |"), (25, "permanently", "added later")):
            self.write("spec.md", GOOD.replace(old, new))
            self.expect(code, "pre-push", "--base", "main", "--spec", "spec.md")
        self.write("spec.md", GOOD)
        self.write("kojo.json", "{}")
        self.expect(15, "pre-push", "--base", "main", "--spec", "spec.md", names="no allowed paths")


if __name__ == "__main__":
    unittest.main()
