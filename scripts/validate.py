#!/usr/bin/env python3
"""Kojo marketplace validator. Standard library only.

Checks that every manifest parses, every plugin entry resolves, every skill,
rule, agent and command has valid frontmatter, hook scripts exist, and no file
contains an em dash or a likely secret. Exit code 0 means clean.

Usage: python3 scripts/validate.py [marketplace-root]
"""
import json
import os
import re
import stat
import sys

ROOT = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), ".."))
errors, warnings = [], []
KEBAB = re.compile(r"^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$")
SEMVER = re.compile(r"^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$")
SECRETS = [
    (re.compile(r"gh[pousr]_[A-Za-z0-9]{30,}"), "GitHub token"),
    (re.compile(r"github_pat_[A-Za-z0-9_]{30,}"), "GitHub token"),
    (re.compile(r"AKIA[0-9A-Z]{16}"), "AWS key"),
    (re.compile(r"xox[baprs]-[A-Za-z0-9-]{10,}"), "Slack token"),
    (re.compile(r"lin_api_[A-Za-z0-9]{20,}"), "Linear key"),
    (re.compile(r"sk-[A-Za-z0-9]{32,}"), "API key"),
    (re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----"), "private key"),
]
EM = "\u2014"


def err(path, msg):
    errors.append("%s: %s" % (os.path.relpath(path, ROOT), msg))


def warn(path, msg):
    warnings.append("%s: %s" % (os.path.relpath(path, ROOT), msg))


def load_json(path):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        err(path, "missing")
    except json.JSONDecodeError as e:
        err(path, "invalid JSON (%s)" % e)
    return None


def parse_frontmatter(path):
    """Return (dict, body) for a small YAML subset, or (None, text) on failure."""
    with open(path, encoding="utf-8") as f:
        text = f.read()
    if not text.startswith("---\n"):
        err(path, "no frontmatter (file must start with ---)")
        return None, text
    end = text.find("\n---\n", 4)
    if end == -1:
        err(path, "frontmatter is not closed with ---")
        return None, text
    block, body = text[4:end], text[end + 5:]
    data, key, lines = {}, None, block.split("\n")
    for line in lines:
        if not line.strip():
            continue
        m = re.match(r"^([A-Za-z][A-Za-z0-9_-]*):\s*(.*)$", line)
        if m and not line.startswith(" "):
            key, val = m.group(1), m.group(2)
            if val == "":
                data[key] = []
            else:
                data[key] = unquote(path, key, val)
        elif key is not None and line.startswith("  ") and re.match(r"^\s+[A-Za-z][A-Za-z0-9_-]*:\s*\S", line) \
                and (data.get(key) == [] or isinstance(data.get(key), dict)):
            if data.get(key) == []:
                data[key] = {}
            k2, v2 = line.strip().split(":", 1)
            data[key][k2.strip()] = unquote(path, key + "." + k2.strip(), v2.strip())
        elif line.lstrip().startswith("- ") and key is not None and isinstance(data.get(key), list):
            data[key].append(unquote(path, key, line.lstrip()[2:].strip()))
        elif key is not None and line.startswith(" "):
            data[key] = (str(data[key]) + " " + line.strip()).strip()
        else:
            err(path, "unparseable frontmatter line: %r" % line)
    return data, body


def unquote(path, key, val):
    if val[:1] in ("'", '"'):
        q = val[0]
        if not val.endswith(q) or len(val) < 2:
            err(path, "frontmatter %s has an unclosed quote" % key)
            return val
        return val[1:-1]
    if val.startswith("[") and val.endswith("]"):
        return [v.strip().strip("'\"") for v in val[1:-1].split(",") if v.strip()]
    if re.search(r":\s", val) or " #" in val:
        err(path, "frontmatter %s has ': ' or ' #' in an unquoted value; wrap it in quotes (invalid YAML otherwise)" % key)
    if val in ("true", "false"):
        return val == "true"
    return val


def check_named(path, kind, expect_name, require_when=False):
    fm, body = parse_frontmatter(path)
    if fm is None:
        return None, body
    name, desc = fm.get("name"), fm.get("description")
    if not name or not isinstance(name, str):
        err(path, "%s frontmatter needs a name" % kind)
    else:
        if not KEBAB.match(name):
            err(path, "name %r must be lowercase kebab-case" % name)
        if expect_name and name != expect_name:
            err(path, "name %r must equal %r" % (name, expect_name))
    if not desc or not isinstance(desc, str):
        err(path, "%s frontmatter needs a description" % kind)
    else:
        if len(desc) > 1024:
            err(path, "description is %d chars (max 1024)" % len(desc))
        if require_when and not re.search(r"\bUse (when|once|to|for)\b", desc):
            err(path, "skill description must say WHEN to use it (a 'Use when ...' sentence; lint_skills.py checks the rest)")
    return fm, body


def scan_text(path):
    try:
        with open(path, encoding="utf-8") as f:
            text = f.read()
    except (UnicodeDecodeError, IsADirectoryError):
        return
    base = os.path.basename(path)
    if EM in text and not base.startswith("Apache-2.0"):
        err(path, "contains an em dash")
    for rx, label in SECRETS:
        if rx.search(text):
            err(path, "looks like it contains a secret (%s)" % label)


def safe_rel(path_value, where, base):
    if not isinstance(path_value, str) or not path_value:
        err(where, "path must be a non-empty string")
        return None
    if os.path.isabs(path_value) or ".." in path_value.split("/"):
        err(where, "path %r must be relative with no .." % path_value)
        return None
    full = os.path.normpath(os.path.join(base, path_value))
    if not os.path.exists(full):
        err(where, "path %r does not exist" % path_value)
        return None
    return full


def check_marketplace(mp_path, manifest_dir, plugin_manifest_dir):
    data = load_json(mp_path)
    if not isinstance(data, dict):
        return []
    for field in ("name", "owner", "plugins"):
        if field not in data:
            err(mp_path, "missing required field %r" % field)
    if "name" in data and not KEBAB.match(str(data["name"])):
        err(mp_path, "name must be kebab-case")
    owner = data.get("owner")
    if not isinstance(owner, dict) or not owner.get("name"):
        err(mp_path, "owner.name is required")
    plugins = data.get("plugins")
    found = []
    if not isinstance(plugins, list) or not plugins:
        err(mp_path, "plugins must be a non-empty array")
        return found
    seen = set()
    for i, p in enumerate(plugins):
        where = mp_path
        if not isinstance(p, dict) or not p.get("name") or not p.get("source"):
            err(where, "plugins[%d] needs name and source" % i)
            continue
        if p["name"] in seen:
            err(where, "duplicate plugin name %r" % p["name"])
        seen.add(p["name"])
        src = safe_rel(p["source"], where, ROOT)
        if not src:
            continue
        pm = load_json(os.path.join(src, plugin_manifest_dir, "plugin.json"))
        if isinstance(pm, dict) and pm.get("name") != p["name"]:
            err(where, "entry name %r differs from plugin.json name %r" % (p["name"], pm.get("name")))
        found.append((p["name"], src))
    return found


def check_plugin(name, root):
    for kind in (".cursor-plugin", ".claude-plugin"):
        mp = os.path.join(root, kind, "plugin.json")
        pm = load_json(mp)
        if not isinstance(pm, dict):
            continue
        if not KEBAB.match(str(pm.get("name", ""))):
            err(mp, "name must be kebab-case")
        if "version" in pm and not SEMVER.match(str(pm["version"])):
            err(mp, "version %r is not semver" % pm["version"])
        if not pm.get("description"):
            err(mp, "description is required")
        for field in ("rules", "agents", "skills", "commands", "hooks", "logo"):
            v = pm.get(field)
            for item in ([v] if isinstance(v, str) else (v if isinstance(v, list) else [])):
                safe_rel(item, mp, root)
    # skills
    sdir = os.path.join(root, "skills")
    skills = []
    if not os.path.isdir(sdir):
        err(sdir, "skills/ folder missing")
    else:
        for d in sorted(os.listdir(sdir)):
            sk = os.path.join(sdir, d, "SKILL.md")
            if not os.path.isfile(sk):
                err(os.path.join(sdir, d), "skill folder has no SKILL.md")
                continue
            fm, body = check_named(sk, "skill", d, require_when=True)
            if fm is not None:
                extra = sorted(set(fm) - {"name", "description", "metadata"})
                if extra:
                    err(sk, "frontmatter keys %s are not agentskills.io; put harness controls in harness/*.yaml" % extra)
                meta = fm.get("metadata")
                if not isinstance(meta, dict) or not meta.get("station") or not SEMVER.match(str(meta.get("version", ""))):
                    err(sk, "metadata needs station and a semver version")
                skills.append(d)
                if "Credit:" not in body:
                    err(sk, "missing a 'Credit:' line (source skill or 'Kojo original')")
                if "Station:" not in body:
                    err(sk, "missing a 'Station:' line")
    # rules
    rdir = os.path.join(root, "rules")
    rules = []
    if os.path.isdir(rdir):
        for f in sorted(os.listdir(rdir)):
            if f.endswith((".mdc", ".md", ".markdown")):
                path = os.path.join(rdir, f)
                fm, _ = parse_frontmatter(path)
                if fm is None:
                    continue
                rules.append(f)
                if not fm.get("description"):
                    err(path, "rule needs a description")
                if "alwaysApply" in fm and not isinstance(fm["alwaysApply"], bool):
                    err(path, "alwaysApply must be true or false")
                if "alwaysApply" not in fm and "globs" not in fm:
                    warn(path, "rule has neither alwaysApply nor globs")
    # agents and commands
    counts = {}
    for sub in ("agents", "commands"):
        d = os.path.join(root, sub)
        counts[sub] = []
        if os.path.isdir(d):
            for f in sorted(os.listdir(d)):
                if f.endswith((".md", ".mdc", ".markdown")):
                    path = os.path.join(d, f)
                    fm, _ = check_named(path, sub[:-1], os.path.splitext(f)[0])
                    if fm is not None:
                        counts[sub].append(f)
    # hooks
    for hp in ("cursor-hooks/hooks.json", "hooks/hooks.json"):
        full = os.path.join(root, hp)
        if not os.path.exists(full):
            continue
        h = load_json(full)
        if not isinstance(h, dict) or "hooks" not in h:
            err(full, "needs a top-level hooks object")
            continue
        for cmd in re.findall(r'"command":\s*"([^"]+)"', open(full, encoding="utf-8").read()):
            if cmd.startswith("kojo guard"):
                continue  # the kojo binary on PATH; "|| exit 2" fails closed when it is missing
            script = cmd.replace("${CLAUDE_PLUGIN_ROOT}/", "").replace("${CURSOR_PLUGIN_ROOT}/", "")
            if script.startswith("./"):
                script = script[2:]
            sp = os.path.join(root, script)
            if not os.path.isfile(sp):
                err(full, "hook script %r not found" % cmd)
            elif not os.stat(sp).st_mode & stat.S_IXUSR:
                err(sp, "hook script is not executable")
    # shell scripts must parse
    for dp, _, files in os.walk(root):
        for f in files:
            if f.endswith(".sh"):
                rc = os.system("bash -n '%s' 2>/dev/null" % os.path.join(dp, f))
                if rc != 0:
                    err(os.path.join(dp, f), "bash syntax error")
    names = {}
    for kind, items in (("skill", skills), ("command", [os.path.splitext(c)[0] for c in counts.get("commands", [])])):
        for n in items:
            if n in names:
                err(root, "name %r is used by both a %s and a %s; Claude Code would load two entries" % (n, names[n], kind))
            names[n] = kind
    return skills, rules, counts


def check_docs(root, skills):
    readme = os.path.join(root, "README.md")
    if not os.path.isfile(readme):
        err(readme, "plugin README.md missing")
        return
    text = open(readme, encoding="utf-8").read()
    for s in skills:
        if s not in text:
            err(readme, "skill %r is not mapped to a station in the README" % s)


def main():
    cursor_mp = os.path.join(ROOT, ".cursor-plugin", "marketplace.json")
    claude_mp = os.path.join(ROOT, ".claude-plugin", "marketplace.json")
    a = check_marketplace(cursor_mp, ".cursor-plugin", ".cursor-plugin")
    b = check_marketplace(claude_mp, ".claude-plugin", ".claude-plugin")
    if sorted(n for n, _ in a) != sorted(n for n, _ in b):
        err(claude_mp, "plugin list differs from the Cursor marketplace manifest")
    summary = []
    for name, src in a:
        skills, rules, counts = check_plugin(name, src)
        check_docs(src, skills)
        summary.append("%s: %d skills, %d rules, %d agents, %d commands" % (name, len(skills), len(rules), len(counts.get("agents", [])), len(counts.get("commands", []))))
    for dp, dn, files in os.walk(ROOT):
        dn[:] = [d for d in dn if d not in (".git", "node_modules")]
        for f in files:
            scan_text(os.path.join(dp, f))
    for line in summary:
        print("found  " + line)
    for w in warnings:
        print("warn   " + w)
    for e in errors:
        print("ERROR  " + e)
    if errors:
        print("\nFAILED: %d error(s)" % len(errors))
        return 1
    print("\nOK: manifests parse, every skill has valid frontmatter, no em dashes, no secrets.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
