#!/usr/bin/env python3
"""Kojo skill-quality linter. Standard library only. Exit 0 means every skill passes.

Scores each SKILL.md 0 to 10 on the Kojo rubric and fails on any hard error:

  trigger (2)     description: third person, "Use when" + "Do not use", 150 to 1024 chars, name == folder
  disclosure (1)  body <= 130 lines and <= 1,300 words; bulky material in references/, templates/, scripts/
  contract (2)    ## Contract with Inputs, Output, Invariants, Terminal states (must name PASS and needs-mukul, G10)
  checks (1)      ## Checks with a fenced block of runnable commands
  failures (1)    ## Failure modes (>= 3 bullets) and ## Never
  alignment (2)   no stale terms; required guardrail tags present for the skill (G1 to G12, D-036)
  hygiene (1)     no em dash, no secrets, every kojo-* reference and relative link resolves

Also: bash -n (and shellcheck when installed) on every .sh, py_compile on every .py,
stale-term scan on rules, agents and commands, and an optional byte-for-byte mirror check.

Usage: python3 scripts/lint_skills.py [--root DIR] [--mirror DIR] [--scores] [--min-score 10]
"""
import argparse
import os
import re
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
EM = "\u2014"
SECRETS = [
    r"gh[pousr]_[A-Za-z0-9]{30,}", r"github_pat_[A-Za-z0-9_]{30,}", r"AKIA[0-9A-Z]{16}",
    r"xox[baprs]-[A-Za-z0-9-]{10,}", r"lin_api_[A-Za-z0-9]{20,}", r"sk-[A-Za-z0-9]{32,}",
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----", r"(?i)(api[_-]?key|secret|token|password)\s*[:=]\s*['\"][A-Za-z0-9/+_-]{16,}['\"]",
]
STALE = [
    (r"(?i)\bsentry\b", "Sentry (Quivly uses PostHog; removed 2026-12-10)"),
    (r"(?i)\b(5|five) (maker )?lanes\b|lane cap of", "old 5-lane cap (no lane cap; WIP cap of 5 PRs, G10)"),
    (r"KOJO-<|DESK-<|kojo/KOJO-|kojo/DESK-<", "hardcoded team key in a pattern (use <KEY>-<id>)"),
    (r"needs-owner", "old needs-owner label (use needs-mukul, G10)"),
    (r"merge --auto|autoMerge\"?\s*:\s*true|auto-merge:\s*true|--admin\b", "auto-merge or admin merge"),
    (r"(?i)tier:0 (is|by) (judg|claim)", "claimed tier:0 (G7: computed only)"),
]
REQUIRED_TAGS = {
    "kojo-setup": [],
    "kojo-intake-triage": ["G7", "G10", "G12"],
    "kojo-grill": ["G9", "D-036"],
    "kojo-spec-freeze": ["G6", "G8", "G9"],
    "kojo-card-split": ["G9", "G10"],
    "kojo-build": ["G2", "G3", "G6", "G8", "G9", "G11"],
    "kojo-diagnose": ["G10"],
    "kojo-inquiry": ["G10"],
    "kojo-review": ["G1", "G6", "G7", "G8", "G11"],
    "kojo-ui-quality": ["G8", "G11"],
    "kojo-witness-proof": ["G8"],
    "kojo-merge-packet": ["G1", "G7", "G10"],
    "kojo-architecture-sweep": ["G6"],
    "kojo-handoff": ["G9", "G10"],
    "kojo-principles": ["G6"],
    "kojo-fanout": ["G10"],
    "kojo-lessons": ["G5", "G12"],
    "kojo-writing": ["G8", "G11"],
    "kojo-docs-pr": ["G6", "G9", "G11", "D-036"],
}
INVARIANT_TERMS = ["PASS", "needs-mukul"]
MAX_LINES, MAX_WORDS = 130, 1300


def frontmatter(text):
    if not text.startswith("---\n"):
        return None, text
    end = text.find("\n---\n", 4)
    if end == -1:
        return None, text
    data = {}
    for line in text[4:end].split("\n"):
        m = re.match(r"^([A-Za-z][\w-]*):\s*(.*)$", line)
        if m:
            v = m.group(2).strip()
            if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
                v = v[1:-1]
            data[m.group(1)] = v
    return data, text[end + 5:]


def section(body, title):
    m = re.search(r"^## %s\s*$(.*?)(?=^## |\Z)" % re.escape(title), body, re.M | re.S)
    return m.group(1) if m else None


class Result:
    def __init__(self, name):
        self.name, self.errors, self.points = name, [], {}

    def score(self, key, pts, ok, msg):
        self.points[key] = self.points.get(key, 0) + (pts if ok else 0)
        if not ok:
            self.errors.append(msg)

    @property
    def total(self):
        return sum(self.points.values())


def lint_skill(skill_dir, all_skills, plugin_root):
    name = os.path.basename(skill_dir)
    path = os.path.join(skill_dir, "SKILL.md")
    r = Result(name)
    text = open(path, encoding="utf-8").read()
    fm, body = frontmatter(text)
    fm = fm or {}
    desc = fm.get("description", "")

    # 1. trigger precision (2)
    r.score("trigger", 0.5, fm.get("name") == name, "frontmatter name must equal folder name")
    r.score("trigger", 0.5, 150 <= len(desc) <= 1024 and not re.match(r"(?i)^(use|i|you|we)\b", desc),
            "description must be 150 to 1024 chars and open in third person (a verb like 'Builds'), not 'Use'/'I'/'You'")
    r.score("trigger", 0.5, "Use when" in desc or "Use for" in desc, "description needs a 'Use when' trigger")
    r.score("trigger", 0.5, "Do not use" in desc, "description needs a 'Do not use' boundary")

    # 2. progressive disclosure (1)
    lines, words = len(body.strip().splitlines()), len(body.split())
    r.score("disclosure", 1, lines <= MAX_LINES and words <= MAX_WORDS,
            "body is %d lines / %d words (budget %d / %d): move bulk to references/" % (lines, words, MAX_LINES, MAX_WORDS))

    # 3. contract (2)
    c = section(body, "Contract") or ""
    for f in ("Inputs", "Output", "Invariants"):
        r.score("contract", 0.33 if f != "Invariants" else 0.34, "**%s:**" % f in c, "Contract missing **%s:**" % f)
    term = re.search(r"\*\*Terminal states:\*\*(.*)", c)
    r.score("contract", 1, bool(term) and all(t in term.group(1) for t in INVARIANT_TERMS),
            "Contract **Terminal states:** must name PASS and needs-mukul (G10)")

    # 4. deterministic checks (1)
    chk = section(body, "Checks") or ""
    r.score("checks", 1, "```" in chk, "## Checks needs a fenced block of runnable commands")

    # 5. failure modes (1)
    fail = section(body, "Failure modes") or ""
    r.score("failures", 0.5, len(re.findall(r"^- ", fail, re.M)) >= 3, "## Failure modes needs at least 3 bullets")
    r.score("failures", 0.5, section(body, "Never") is not None, "## Never section missing")

    # 6. alignment (2)
    stale = [why for rx, why in STALE if re.search(rx, text)]
    r.score("alignment", 1, not stale, "stale terms: " + "; ".join(stale))
    missing = [t for t in REQUIRED_TAGS.get(name, []) if not re.search(r"\b%s\b" % re.escape(t), body)]
    r.score("alignment", 1, not missing and name in REQUIRED_TAGS,
            "missing guardrail tags %s" % missing if missing else "skill not in REQUIRED_TAGS map")

    # 7. hygiene (1)
    bad = []
    if EM in text:
        bad.append("em dash")
    if any(re.search(rx, text) for rx in SECRETS):
        bad.append("likely secret")
    for ref in set(re.findall(r"`(kojo-[a-z-]+)`", text)):
        if ref not in all_skills and ref not in ("kojo-check", "kojo-guard", "kojo-skills", "kojo-marketplace") \
                and not os.path.exists(os.path.join(plugin_root, "agents", ref + ".md")) \
                and not os.path.exists(os.path.join(plugin_root, "commands", ref + ".md")):
            bad.append("unknown skill %s" % ref)
    for link in re.findall(r"\]\(([^)#]+)\)", text):
        if not re.match(r"[a-z]+:", link) and not os.path.exists(os.path.normpath(os.path.join(skill_dir, link))):
            bad.append("broken link %s" % link)
        elif not re.match(r"[a-z]+:", link) and not os.path.normpath(os.path.join(skill_dir, link)).startswith(plugin_root):
            bad.append("link leaves the plugin %s" % link)
    r.score("hygiene", 1, not bad, "hygiene: " + ", ".join(bad))
    return r


def scan_other(plugin_root, errors):
    for sub in ("rules", "agents", "commands"):
        d = os.path.join(plugin_root, sub)
        for f in sorted(os.listdir(d)) if os.path.isdir(d) else []:
            t = open(os.path.join(d, f), encoding="utf-8").read()
            for rx, why in STALE:
                if re.search(rx, t):
                    errors.append("%s/%s: stale term: %s" % (sub, f, why))
            if EM in t:
                errors.append("%s/%s: em dash" % (sub, f))


def check_scripts(root, errors, notes):
    sc = shutil.which("shellcheck")
    for dp, dn, files in os.walk(root):
        dn[:] = [d for d in dn if d not in (".git", "__pycache__")]
        for f in files:
            p = os.path.join(dp, f)
            if f.endswith(".sh"):
                if subprocess.run(["bash", "-n", p], capture_output=True).returncode:
                    errors.append("%s: bash -n failed" % os.path.relpath(p, root))
                if not os.access(p, os.X_OK):
                    errors.append("%s: not executable" % os.path.relpath(p, root))
                if sc and subprocess.run([sc, "-S", "warning", p], capture_output=True).returncode:
                    errors.append("%s: shellcheck warnings" % os.path.relpath(p, root))
            elif f.endswith(".py"):
                try:
                    compile(open(p, encoding="utf-8").read(), p, "exec")
                except SyntaxError as e:
                    errors.append("%s: syntax error line %s" % (os.path.relpath(p, root), e.lineno))
    notes.append("shellcheck %s" % ("ran" if sc else "not installed (bash -n only)"))


def mirror(skills_root, other, errors):
    for dp, dn, files in os.walk(skills_root):
        for f in files:
            a = os.path.join(dp, f)
            b = os.path.join(other, os.path.relpath(a, skills_root))
            if not os.path.exists(b) or open(a, "rb").read() != open(b, "rb").read():
                errors.append("mirror drift: %s" % os.path.relpath(a, skills_root))
    for dp, dn, files in os.walk(other):
        for f in files:
            b = os.path.join(dp, f)
            rel = os.path.relpath(b, other)
            if rel != "INDEX.md" and not os.path.exists(os.path.join(skills_root, rel)):
                errors.append("mirror has extra file: %s" % rel)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=os.path.join(HERE, ".."))
    ap.add_argument("--mirror", help="a second copy of skills/ that must match byte for byte (INDEX.md allowed)")
    ap.add_argument("--scores", action="store_true", help="print every rubric score")
    ap.add_argument("--min-score", type=float, default=10)
    a = ap.parse_args()
    root = os.path.abspath(a.root)
    plugins = os.path.join(root, "plugins")
    errors, notes, results = [], [], []
    for plugin in sorted(os.listdir(plugins)):
        proot = os.path.join(plugins, plugin)
        sroot = os.path.join(proot, "skills")
        if not os.path.isdir(sroot):
            continue
        names = sorted(d for d in os.listdir(sroot) if os.path.isfile(os.path.join(sroot, d, "SKILL.md")))
        for n in names:
            results.append(lint_skill(os.path.join(sroot, n), set(names), proot))
        for n in REQUIRED_TAGS:
            if n not in names:
                errors.append("expected skill %s is missing" % n)
        scan_other(proot, errors)
        if a.mirror:
            mirror(sroot, os.path.abspath(a.mirror), errors)
    check_scripts(root, errors, notes)
    keys = ["trigger", "disclosure", "contract", "checks", "failures", "alignment", "hygiene"]
    if a.scores:
        print("%-26s %s  total" % ("skill", " ".join("%-10s" % k for k in keys)))
    for r in results:
        if a.scores:
            print("%-26s %s  %4.1f" % (r.name, " ".join("%-10.1f" % r.points.get(k, 0) for k in keys), r.total))
        if r.total < a.min_score - 1e-6:
            for e in r.errors:
                errors.append("%s: %s" % (r.name, e))
    avg = sum(r.total for r in results) / max(len(results), 1)
    print("skills %d, average %.1f/10, at 10: %d" % (len(results), avg, sum(1 for r in results if r.total >= 9.999)))
    for n in notes:
        print("note   " + n)
    for e in errors:
        print("ERROR  " + e)
    if errors:
        print("\nFAILED: %d error(s)" % len(errors))
        return 1
    print("\nOK: every skill scores 10/10, scripts parse, no stale terms, no em dashes, no secrets.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
