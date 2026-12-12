#!/usr/bin/env python3
"""Kojo skill linter v2 (Kojo v2.0.0, D-037). Standard library only. Exit 0 means every check passes.

Per skill (plugins/*/skills/<name>/):
  shape        SKILL.md <= 80 lines; frontmatter keys only name, description, metadata (agentskills.io);
               metadata.station and metadata.version (== plugin version); name == folder
  trigger      description 150 to 1024 chars, third person, a "Use when/for" trigger and a "Do not use" boundary
  contract     ## Contract with Inputs, Output, Invariants, Terminal states naming PASS and needs-owner (G10)
  safety       ## Impossible card, ## Untrusted input, a decision table, ## Checks with a fenced block
  report       ## Report naming "What did not run"; ## Failure modes (>= 3 bullets); ## Never
  loop         a Feedback line routed to kojo-lessons; Cost line on expensive skills; Excuses to reject and
               Stop now on the core skills
  references   references/worked-example.md with an A/B marker; references one level deep; any reference
               over 100 lines has a ## Contents TOC; every link and kojo-* name resolves
  supply chain no "required first step: run this script" lure, no curl|sh, no wget|sh
  alignment    required guardrail tags per skill; no stale terms
Plugin-wide:
  every file: 0 em dashes, 0 likely secrets, 0 company or person names (quivly, mukul, DESK- keys), so the plugin
  stays repo-, company- and user-agnostic; rules/KOJO-RULES.md <= 8192 bytes; skills.lock.json schema and
  hashes; harness/{claude,codex,grok}.yaml match the station menus in KOJO-RULES.md; the guard matches its
  SHA-256 pin; bash -n and shellcheck on .sh, compile on .py; optional byte-for-byte mirror check.

Usage: python3 scripts/lint_skills.py [--root DIR] [--mirror DIR] [--shellcheck PATH] [--verbose]
"""
import argparse
import importlib.util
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
AGNOSTIC = re.compile(r"(?i)quivly|mukul|\bdesk-")
STALE = [
    (r"(?i)\bsentry\b", "Sentry (removed 2026-12-10; use the repo's monitoring tool)"),
    (r"(?i)\b(5|five) (maker )?lanes\b|lane cap of", "old 5-lane cap (no lane cap; WIP cap of 5 PRs, G10)"),
    (r"KOJO-<|DESK-|kojo/KOJO-", "hardcoded team key (use <KEY>-<id>)"),
    (r"needs-mukul", "person-specific label (use needs-owner, G10)"),
    (r"merge --auto|autoMerge\"?\s*:\s*true|auto-merge:\s*true|--admin\b", "auto-merge or admin merge"),
    (r"(?i)tier:0 (is|by) (judg|claim)", "claimed tier:0 (G7: computed only)"),
]
SUPPLY = [
    (r"(?i)(required|mandatory|must)\s+(first\s+)?step[^\n]{0,60}\b(run|execute)\s+(this|the following|the attached)\s+script", "first-step script lure"),
    (r"curl[^|\n]*\|\s*(sudo\s+)?(ba|z)?sh\b", "curl piped to a shell"),
    (r"wget[^|\n]*\|\s*(sudo\s+)?(ba|z)?sh\b", "wget piped to a shell"),
]
REQUIRED_TAGS = {
    "kojo-setup": [], "kojo-intake-triage": ["G7", "G10", "G12"], "kojo-grill": ["G9", "D-036"],
    "kojo-spec-freeze": ["G6", "G8", "G9"], "kojo-card-split": ["G9", "G10"],
    "kojo-build": ["G2", "G3", "G6", "G8", "G9", "G11"], "kojo-diagnose": ["G10"], "kojo-inquiry": ["G10"],
    "kojo-review": ["G1", "G6", "G7", "G8", "G11"], "kojo-witness-proof": ["G8"],
    "kojo-merge-packet": ["G1", "G7", "G10"], "kojo-architecture-sweep": ["G6"], "kojo-handoff": ["G9", "G10"],
    "kojo-fanout": ["G10"], "kojo-lessons": ["G5", "G12"], "kojo-docs-pr": ["G6", "G9", "G11", "D-036"],
    "kojo-design-system": ["G6", "G11"], "kojo-ui-craft": ["G11"], "kojo-design-review": ["G8", "G11"],
}
CORE_DISCIPLINE = {"kojo-build", "kojo-review", "kojo-witness-proof", "kojo-spec-freeze", "kojo-merge-packet",
                   "kojo-diagnose", "kojo-design-review"}
EXPENSIVE = {"kojo-architecture-sweep", "kojo-build", "kojo-design-review", "kojo-diagnose", "kojo-fanout",
             "kojo-inquiry", "kojo-lessons", "kojo-review", "kojo-witness-proof"}
FM_KEYS = {"name", "description", "metadata"}
MAX_LINES = 80
RULES_MAX = 8192
HARNESS_KEYS = {
    "claude": {"menus", "allowed-tools", "disable-model-invocation", "context"},
    "codex": {"menus", "allow_implicit_invocation", "sandbox"},
    "grok": {"menus", "invocation", "tools", "fresh_context"},
}


def frontmatter(text):
    """Returns (top-level dict, metadata dict, body) or (None, None, text)."""
    if not text.startswith("---\n"):
        return None, None, text
    end = text.find("\n---\n", 4)
    if end == -1:
        return None, None, text
    top, meta, cur = {}, {}, None
    for line in text[4:end].split("\n"):
        m = re.match(r"^([A-Za-z][\w-]*):\s*(.*)$", line)
        n = re.match(r"^\s+([A-Za-z][\w-]*):\s*(.*)$", line)
        if m:
            v = m.group(2).strip()
            if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
                v = v[1:-1]
            top[m.group(1)] = v
            cur = m.group(1)
        elif n and cur == "metadata":
            meta[n.group(1)] = n.group(2).strip().strip("\"'")
    return top, meta, text[end + 5:]


def section(body, title):
    m = re.search(r"^## %s[^\n]*$(.*?)(?=^## |\Z)" % re.escape(title), body, re.M | re.S)
    return m.group(1) if m else None


def read(p):
    with open(p, encoding="utf-8") as f:
        return f.read()


def lint_skill(sdir, names, proot, version):
    name = os.path.basename(sdir)
    errs = []
    e = errs.append
    text = read(os.path.join(sdir, "SKILL.md"))
    top, meta, body = frontmatter(text)
    if top is None:
        return ["no frontmatter"]
    lines = len(text.rstrip("\n").split("\n"))
    if lines > MAX_LINES:
        e("SKILL.md is %d lines (max %d): move detail to references/" % (lines, MAX_LINES))
    extra = set(top) - FM_KEYS
    if extra:
        e("frontmatter keys %s are not agentskills.io (name, description, metadata); harness controls go in harness/*.yaml" % sorted(extra))
    if top.get("name") != name:
        e("frontmatter name must equal the folder name")
    if not meta.get("station"):
        e("metadata.station missing")
    if meta.get("version") != version:
        e("metadata.version %r must equal the plugin version %s" % (meta.get("version"), version))
    desc = top.get("description", "")
    if not 150 <= len(desc) <= 1024 or re.match(r"(?i)^(use|i|you|we)\b", desc):
        e("description must be 150 to 1024 chars and open in third person")
    if "Use when" not in desc and "Use for" not in desc:
        e("description needs a 'Use when' trigger")
    if "Do not use" not in desc:
        e("description needs a 'Do not use' boundary")
    c = section(body, "Contract") or ""
    for f in ("Inputs", "Output", "Invariants"):
        if "**%s:**" % f not in c:
            e("Contract missing **%s:**" % f)
    term = re.search(r"\*\*Terminal states:\*\*(.*)", c)
    if not term or "PASS" not in term.group(1) or "needs-owner" not in term.group(1):
        e("Contract **Terminal states:** must name PASS and needs-owner (G10)")
    if section(body, "Impossible card") is None:
        e("## Impossible card section missing")
    if section(body, "Untrusted input") is None:
        e("## Untrusted input section missing")
    outside = body.replace(c, "")
    if not re.search(r"^\|.*\|\n\|[-| :]+\|$", outside, re.M):
        e("needs a decision table (markdown table outside the Contract)")
    if "\x60\x60\x60" not in (section(body, "Checks") or ""):
        e("## Checks needs a fenced block of runnable commands")
    if "What did not run" not in (section(body, "Report") or ""):
        e("## Report must name 'What did not run'")
    if len(re.findall(r"^- ", section(body, "Failure modes") or "", re.M)) < 3:
        e("## Failure modes needs at least 3 bullets")
    if section(body, "Never") is None:
        e("## Never section missing")
    fb = re.search(r"^Feedback:.*$", body, re.M)
    if not fb or ("kojo-lessons" not in fb.group(0) and name != "kojo-lessons"):
        e("needs a 'Feedback:' line routed to kojo-lessons (#16)")
    if name in EXPENSIVE and not re.search(r"^Cost:", body, re.M):
        e("expensive skill needs a 'Cost:' line")
    if name in CORE_DISCIPLINE:
        for s in ("Excuses to reject", "Stop now"):
            if section(body, s) is None:
                e("core skill needs ## %s" % s)
    missing = [t for t in REQUIRED_TAGS.get(name, []) if not re.search(r"\b%s\b" % re.escape(t), body)]
    if name not in REQUIRED_TAGS:
        e("skill not in REQUIRED_TAGS")
    elif missing:
        e("missing guardrail tags %s" % missing)
    # references
    rdir = os.path.join(sdir, "references")
    we = os.path.join(rdir, "worked-example.md")
    if not os.path.isfile(we):
        e("references/worked-example.md missing")
    elif "**A/B:**" not in read(we):
        e("worked-example.md needs an **A/B:** marker")
    files = [os.path.join(sdir, "SKILL.md")]
    if os.path.isdir(rdir):
        for f in sorted(os.listdir(rdir)):
            p = os.path.join(rdir, f)
            if os.path.isdir(p):
                e("references/%s is nested; keep references one level deep" % f)
            elif f.endswith(".md"):
                files.append(p)
                t = read(p)
                if len(t.split("\n")) > 100 and "## Contents" not in t:
                    e("references/%s is over 100 lines and needs a ## Contents TOC" % f)
    for p in files:
        t = read(p)
        rel = os.path.relpath(p, sdir)
        for rx, why in STALE:
            if re.search(rx, t):
                e("%s: stale term: %s" % (rel, why))
        for rx, why in SUPPLY:
            if re.search(rx, t):
                e("%s: supply-chain lure: %s" % (rel, why))
        for ref in set(re.findall(r"\x60(kojo-[a-z-]+)\x60", t)):
            if ref not in names and ref not in ("kojo-check", "kojo-guard", "kojo-skills", "kojo-marketplace", "kojo-install") \
                    and not os.path.exists(os.path.join(proot, "agents", ref + ".md")) \
                    and not os.path.exists(os.path.join(proot, "commands", ref + ".md")):
                e("%s: unknown skill %s" % (rel, ref))
        for link in re.findall(r"\]\(([^)#\s]+)\)", t):
            if re.match(r"[a-z]+:", link):
                continue
            target = os.path.normpath(os.path.join(os.path.dirname(p), link))
            if not os.path.exists(target):
                e("%s: broken link %s" % (rel, link))
            elif not target.startswith(proot):
                e("%s: link leaves the plugin %s" % (rel, link))
    return errs


def scan_tree(proot, errors):
    """Every text file in the plugin: no em dash, no secret, no company or person names."""
    n = 0
    for dp, dn, fs in os.walk(proot):
        dn[:] = [d for d in dn if d not in ("__pycache__", ".git")]
        for f in fs:
            p = os.path.join(dp, f)
            try:
                t = read(p)
            except UnicodeDecodeError:
                continue
            n += 1
            rel = os.path.relpath(p, proot)
            if EM in t:
                errors.append("%s: em dash" % rel)
            if any(re.search(rx, t) for rx in SECRETS):
                errors.append("%s: likely secret" % rel)
            m = AGNOSTIC.search(t)
            if m:
                errors.append("%s: names %r; the plugin must stay repo-, company- and user-agnostic (move it to examples/)" % (rel, m.group(0)))
            if f.endswith((".md", ".mdc")) and not rel.startswith("skills/"):
                for rx, why in STALE:
                    if re.search(rx, t):
                        errors.append("%s: stale term: %s" % (rel, why))
    return n


def load_installer(proot):
    spec = importlib.util.spec_from_file_location("kojo_install", os.path.join(proot, "scripts", "kojo-install.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def menus_from_rules(text):
    sec = re.search(r"## Station skill menus\n(.*?)(?=\n## )", text, re.S)
    out = {}
    for row in re.findall(r"^\| ([A-Z][a-z]+) \| ([a-z, -]+) \|$", sec.group(1) if sec else "", re.M):
        for s in row[1].split(","):
            out.setdefault("kojo-" + s.strip(), set()).add(row[0])
    return out


def check_plugin_files(proot, names, errors):
    rules = os.path.join(proot, "rules", "KOJO-RULES.md")
    if not os.path.isfile(rules):
        errors.append("rules/KOJO-RULES.md missing")
        return
    size = os.path.getsize(rules)
    if size > RULES_MAX:
        errors.append("rules/KOJO-RULES.md is %d bytes (max %d)" % (size, RULES_MAX))
    menus = menus_from_rules(read(rules))
    inst = load_installer(proot)
    for p in inst.verify_lock():
        errors.append("skills.lock.json: " + p)
    for h, keys in HARNESS_KEYS.items():
        path = os.path.join(proot, "harness", h + ".yaml")
        if not os.path.isfile(path):
            errors.append("harness/%s.yaml missing" % h)
            continue
        try:
            cfg = inst.load_yaml(path)
        except ValueError as ex:
            errors.append(str(ex))
            continue
        if cfg.get("harness") != h or cfg.get("install_target") != "~/.agents/skills":
            errors.append("harness/%s.yaml: harness name or install_target (~/.agents/skills) wrong" % h)
        sk = cfg.get("skills", {})
        if set(sk) != set(names):
            errors.append("harness/%s.yaml: skills differ from skills/: %s" % (h, sorted(set(sk) ^ set(names))))
        for n, ctl in sk.items():
            if set(ctl) != keys:
                errors.append("harness/%s.yaml: %s keys %s, want %s" % (h, n, sorted(ctl), sorted(keys)))
            want = sorted(menus.get(n, {"owner"}))
            if sorted(ctl.get("menus", [])) != want:
                errors.append("harness/%s.yaml: %s menus %s drift from KOJO-RULES.md %s" % (h, n, ctl.get("menus"), want))
    guard = os.path.join(proot, "scripts", "kojo-guard.sh")
    if os.path.isfile(guard):
        r = subprocess.run(["bash", guard, "--verify"], capture_output=True, text=True)
        if r.returncode:
            errors.append("scripts/kojo-guard.sh does not match kojo-guard.sh.sha256 (%s)" % r.stdout.strip())


def check_scripts(root, errors, notes, sc):
    for dp, dn, files in os.walk(root):
        dn[:] = [d for d in dn if d not in (".git", "__pycache__")]
        for f in files:
            p = os.path.join(dp, f)
            rel = os.path.relpath(p, root)
            if f.endswith(".sh"):
                if subprocess.run(["bash", "-n", p], capture_output=True).returncode:
                    errors.append("%s: bash -n failed" % rel)
                if not os.access(p, os.X_OK):
                    errors.append("%s: not executable" % rel)
                if sc and subprocess.run([sc, "-S", "warning", p], capture_output=True).returncode:
                    errors.append("%s: shellcheck warnings" % rel)
            elif f.endswith(".py"):
                try:
                    compile(read(p), p, "exec")
                except SyntaxError as ex:
                    errors.append("%s: syntax error line %s" % (rel, ex.lineno))
    notes.append("shellcheck %s" % ("ran" if sc else "not installed (bash -n only)"))


def mirror(skills_root, other, errors):
    for dp, dn, files in os.walk(skills_root):
        dn[:] = [d for d in dn if d != "__pycache__"]
        for f in files:
            a = os.path.join(dp, f)
            b = os.path.join(other, os.path.relpath(a, skills_root))
            if not os.path.exists(b) or read(a) != read(b):
                errors.append("mirror drift: %s" % os.path.relpath(a, skills_root))
    for dp, dn, files in os.walk(other):
        dn[:] = [d for d in dn if d != "__pycache__"]
        for f in files:
            rel = os.path.relpath(os.path.join(dp, f), other)
            if rel != "INDEX.md" and not os.path.exists(os.path.join(skills_root, rel)):
                errors.append("mirror has extra file: %s" % rel)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=os.path.join(HERE, ".."))
    ap.add_argument("--mirror", help="a second copy of skills/ that must match byte for byte (INDEX.md allowed)")
    ap.add_argument("--shellcheck", default=shutil.which("shellcheck"))
    ap.add_argument("--verbose", action="store_true")
    a = ap.parse_args()
    root = os.path.abspath(a.root)
    errors, notes, ok, total, scanned = [], [], 0, 0, 0
    for plugin in sorted(os.listdir(os.path.join(root, "plugins"))):
        proot = os.path.join(root, "plugins", plugin)
        sroot = os.path.join(proot, "skills")
        if not os.path.isdir(sroot):
            continue
        import json
        version = json.load(open(os.path.join(proot, ".claude-plugin", "plugin.json")))["version"]
        names = sorted(d for d in os.listdir(sroot) if os.path.isfile(os.path.join(sroot, d, "SKILL.md")))
        for n in names:
            errs = lint_skill(os.path.join(sroot, n), set(names), proot, version)
            total += 1
            ok += not errs
            errors += ["%s: %s" % (n, x) for x in errs]
            if a.verbose:
                print("%-26s %s" % (n, "ok" if not errs else "%d error(s)" % len(errs)))
        errors += ["expected skill %s is missing" % n for n in REQUIRED_TAGS if n not in names]
        scanned += scan_tree(proot, errors)
        check_plugin_files(proot, names, errors)
        if a.mirror:
            mirror(sroot, os.path.abspath(a.mirror), errors)
    check_scripts(root, errors, notes, a.shellcheck)
    print("skills %d, passing %d; plugin files scanned %d" % (total, ok, scanned))
    for n in notes:
        print("note   " + n)
    for x in errors:
        print("ERROR  " + x)
    if errors:
        print("\nFAILED: %d error(s)" % len(errors))
        return 1
    print("\nOK: every skill passes v2 shape, safety and reference checks; lock, harness, guard pin, scripts clean; 0 em dashes, 0 secrets, 0 company or person names.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
