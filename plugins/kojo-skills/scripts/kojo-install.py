#!/usr/bin/env python3
"""Kojo skill installer (v2.0.0, D-037 items #24 and #27). Standard library only.

Installs the Kojo skills into one agent harness by pinned hash, never from a live repo:

  1. reads skills.lock.json and checks every skill folder's SHA-256 (exit 4 on drift)
  2. reads harness/<claude|codex|grok>.yaml for the target and each skill's controls
  3. copies each skill to <target>/<skill>/ and adds only that harness's controls:
       claude: allowed-tools, disable-model-invocation and context into the copy's frontmatter
       codex:  agents/openai.yaml with policy.allow_implicit_invocation
       grok:   kojo-harness.yaml next to SKILL.md
  4. writes <target>/.kojo-installed.json (version, hashes, harness)

The source SKILL.md files stay pure agentskills.io (name, description, metadata).
Never runs a script from a skill. Refuses to overwrite a folder it did not install.

Usage:
  kojo-install.py --harness claude [--target DIR] [--dry-run]
  kojo-install.py --verify            check skills.lock.json against skills/ (exit 0 or 4)
  kojo-install.py --write-lock        owner only: re-pin after a reviewed skill change
Exit codes: 0 ok, 2 usage, 4 lock drift, 5 target holds a non-Kojo folder.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import sys

PLUGIN = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
SKILLS = os.path.join(PLUGIN, "skills")
LOCK = os.path.join(PLUGIN, "skills.lock.json")
HARNESSES = ("claude", "codex", "grok")


def fix(msg):
    print("FIX:  " + msg)


def skill_names(root=SKILLS):
    return sorted(d for d in os.listdir(root) if os.path.isfile(os.path.join(root, d, "SKILL.md")))


def dir_hash(path):
    """SHA-256 over sorted 'relpath NUL sha256(bytes)' lines; ignores caches."""
    h, n = hashlib.sha256(), 0
    files = []
    for dp, dn, fs in os.walk(path):
        dn[:] = sorted(d for d in dn if d not in ("__pycache__", ".git"))
        files += [os.path.join(dp, f) for f in fs if not f.endswith(".pyc")]
    for p in sorted(files, key=lambda x: os.path.relpath(x, path)):
        rel = os.path.relpath(p, path).replace(os.sep, "/")
        with open(p, "rb") as f:
            h.update(("%s\0%s\n" % (rel, hashlib.sha256(f.read()).hexdigest())).encode())
        n += 1
    return h.hexdigest(), n


def skill_version(name, root=SKILLS):
    text = open(os.path.join(root, name, "SKILL.md"), encoding="utf-8").read()
    m = re.search(r'^\s+version:\s*"?([0-9.]+)"?\s*$', text, re.M)
    return m.group(1) if m else "0.0.0"


def build_lock(root=SKILLS):
    skills = {}
    for n in skill_names(root):
        digest, count = dir_hash(os.path.join(root, n))
        skills[n] = {"version": skill_version(n, root), "sha256": digest, "files": count}
    return {"schema": 1, "algorithm": "sha256", "version": "2.0.0", "skills": skills}


def verify_lock(lock_path=LOCK, root=SKILLS):
    """Return a list of problems; empty means the lock matches skills/ exactly."""
    try:
        lock = json.load(open(lock_path, encoding="utf-8"))
    except (OSError, ValueError) as e:
        return ["skills.lock.json unreadable: %s" % e]
    probs = []
    if lock.get("schema") != 1 or lock.get("algorithm") != "sha256" or not isinstance(lock.get("skills"), dict):
        return ["skills.lock.json must have schema 1, algorithm sha256 and a skills map"]
    have, pinned = set(skill_names(root)), set(lock["skills"])
    probs += ["skill %s is not pinned in skills.lock.json" % n for n in sorted(have - pinned)]
    probs += ["skills.lock.json pins missing skill %s" % n for n in sorted(pinned - have)]
    for n in sorted(have & pinned):
        e = lock["skills"][n]
        if not re.fullmatch(r"[0-9a-f]{64}", str(e.get("sha256", ""))):
            probs.append("%s: sha256 is not 64 hex chars" % n)
            continue
        digest, count = dir_hash(os.path.join(root, n))
        if digest != e["sha256"] or count != e.get("files"):
            probs.append("%s: folder hash does not match skills.lock.json" % n)
        if e.get("version") != skill_version(n, root):
            probs.append("%s: version differs from SKILL.md metadata" % n)
    return probs


def scalar(v):
    v = v.strip()
    if v.startswith("[") and v.endswith("]"):
        return [scalar(x) for x in v[1:-1].split(",") if x.strip()]
    if v in ("true", "false"):
        return v == "true"
    if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
        return v[1:-1]
    return v


def load_yaml(path):
    """The small YAML subset the harness files use: nested maps by 2-space indent, scalars, inline lists."""
    root, stack = {}, [(-1, None)]
    stack[0] = (-1, root)
    for raw in open(path, encoding="utf-8"):
        line = raw.split(" #")[0].rstrip() if not raw.lstrip().startswith("#") else ""
        if not line.strip():
            continue
        ind = len(line) - len(line.lstrip())
        m = re.match(r"^([A-Za-z0-9_.-]+):\s*(.*)$", line.strip())
        if not m:
            raise ValueError("%s: unparseable line %r" % (path, raw.rstrip()))
        while stack[-1][0] >= ind:
            stack.pop()
        parent = stack[-1][1]
        if m.group(2) == "":
            parent[m.group(1)] = {}
            stack.append((ind, parent[m.group(1)]))
        else:
            parent[m.group(1)] = scalar(m.group(2))
    return root


def harness(name):
    return load_yaml(os.path.join(PLUGIN, "harness", name + ".yaml"))


def yaml_list(v):
    return "[" + ", ".join(v) + "]"


def install(h, target, dry):
    probs = verify_lock()
    if probs:
        for p in probs:
            print("DRIFT " + p)
        fix("review the skill change, then the owner runs: python3 scripts/kojo-install.py --write-lock")
        return 4
    cfg = harness(h)
    target = os.path.abspath(os.path.expanduser(target or cfg["install_target"]))
    lock = json.load(open(LOCK, encoding="utf-8"))
    manifest = os.path.join(target, ".kojo-installed.json")
    owned = set(json.load(open(manifest)).get("skills", {})) if os.path.isfile(manifest) else set()
    for n in cfg["skills"]:
        dest = os.path.join(target, n)
        if os.path.exists(dest) and n not in owned:
            print("STOP  %s exists and was not installed by Kojo" % dest)
            fix("move or rename %s yourself, then rerun" % dest)
            return 5
    if dry:
        for n in cfg["skills"]:
            print("would install %s -> %s" % (n, os.path.join(target, n)))
        return 0
    os.makedirs(target, exist_ok=True)
    for n, ctl in cfg["skills"].items():
        dest = os.path.join(target, n)
        if os.path.exists(dest):
            shutil.rmtree(dest)
        shutil.copytree(os.path.join(SKILLS, n), dest, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
        if h == "claude":
            p = os.path.join(dest, "SKILL.md")
            text = open(p, encoding="utf-8").read()
            extra = "allowed-tools: %s\ndisable-model-invocation: %s\n" % (
                " ".join(ctl["allowed-tools"]), "true" if ctl["disable-model-invocation"] else "false")
            if ctl.get("context") == "fork":
                extra += "context: fork\n"
            end = text.index("\n---\n", 4)
            open(p, "w", encoding="utf-8").write(text[:end + 1] + extra + text[end + 1:])
        elif h == "codex":
            os.makedirs(os.path.join(dest, "agents"), exist_ok=True)
            open(os.path.join(dest, "agents", "openai.yaml"), "w").write(
                "policy:\n  allow_implicit_invocation: %s\n  sandbox: %s\n" % (
                    "true" if ctl["allow_implicit_invocation"] else "false", ctl["sandbox"]))
        else:
            open(os.path.join(dest, "kojo-harness.yaml"), "w").write(
                "invocation: %s\ntools: %s\nfresh_context: %s\n" % (
                    ctl["invocation"], yaml_list(ctl["tools"]), "true" if ctl["fresh_context"] else "false"))
    json.dump({"harness": h, "version": lock["version"],
               "skills": {n: lock["skills"][n]["sha256"] for n in cfg["skills"]}},
              open(manifest, "w"), indent=2, sort_keys=True)
    print("installed %d skills for %s into %s" % (len(cfg["skills"]), h, target))
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(prog="kojo-install")
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--harness", choices=HARNESSES)
    g.add_argument("--verify", action="store_true")
    g.add_argument("--write-lock", action="store_true")
    ap.add_argument("--target")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args(argv)
    if a.write_lock:
        json.dump(build_lock(), open(LOCK, "w"), indent=2, sort_keys=True)
        open(LOCK, "a").write("\n")
        print("pinned %d skills in %s" % (len(skill_names()), LOCK))
        return 0
    if a.verify:
        probs = verify_lock()
        for p in probs:
            print("DRIFT " + p)
        if probs:
            fix("review the skill change, then the owner runs: python3 scripts/kojo-install.py --write-lock")
            return 4
        print("skills.lock.json matches %d skills" % len(skill_names()))
        return 0
    return install(a.harness, a.target, a.dry_run)


if __name__ == "__main__":
    sys.exit(main())
