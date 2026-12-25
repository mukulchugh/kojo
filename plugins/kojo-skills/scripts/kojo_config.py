#!/usr/bin/env python3
"""Validate the one Kojo repo file (kojo.json at the repo root) against kojo.schema.json.

Ships twice with identical bytes: standalone as validate_config.py next to kojo.schema.json,
and in the plugin as scripts/kojo_config.py (behind kojo-check.py config, schema in ../schemas/).

Zero external dependencies. Implements the JSON Schema 2020-12 subset the Kojo
schemas use, plus these Kojo keywords:
  x-kojo-glob       value must be a well-formed repo-relative glob
  x-kojo-model      value must not name a model Kojo never runs (same rules as station_models.rs)
  x-kojo-regex      value must compile and stay portable across regex engines
  x-kojo-command    value must not push, merge, tag, skip hooks, or carry secrets
  x-kojo-invariant  a const that is a safety invariant (clearer message)

Usage:
  validate_config.py [KOJO_JSON] [--schema PATH] [--repo-root DIR] [--print-effective]
Exit codes: 0 valid, 1 invalid, 2 usage or unreadable input.
Every error prints an ERROR line and an exact FIX line.
"""
import difflib
import glob as globmod
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_SCHEMA = next((p for p in (os.path.join(HERE, "kojo.schema.json"), os.path.join(HERE, "..", "schemas", "kojo.schema.json"))
                       if os.path.isfile(p)), os.path.join(HERE, "kojo.schema.json"))

FORBIDDEN_COMMAND = [
    (r"\bgit\s+(-\S+\s+)*(push|tag)\b", "git push or tag"),
    (r"\bgh\s+pr\s+merge\b", "gh pr merge"),
    (r"\bgh\s+api\b[^|;&]*\bmerge\b", "GitHub API merge"),
    (r"--no-verify\b", "--no-verify"),
    (r"\bgit\s+merge\b", "git merge"),
    (r"--force(-with-lease)?\b", "force flag"),
    (r"\bcurl\b[^|;&]*\|\s*(ba|z)?sh\b", "pipe to shell"),
]
SECRET_PATTERNS = [
    (r"\bsk-[A-Za-z0-9_-]{16,}", "API key (sk-)"),
    (r"\bwhsec_[A-Za-z0-9]{8,}", "webhook secret (whsec_)"),
    (r"\bgh[pousr]_[A-Za-z0-9]{20,}", "GitHub token"),
    (r"\bxox[abprs]-[A-Za-z0-9-]{10,}", "Slack token"),
    (r"\bAKIA[0-9A-Z]{16}\b", "AWS access key"),
    (r"(postgres(ql)?|mysql|mongodb(\+srv)?|redis)://[^\s/:@]+:[^\s/@]+@", "URL with password"),
    (r"-----BEGIN [A-Z ]*PRIVATE KEY-----", "private key"),
]


class Err:
    def __init__(self, path, msg, fix, level="ERROR"):
        self.path, self.msg, self.fix, self.level = path, msg, fix, level

    def lines(self):
        return ["%s %s: %s" % (self.level, self.path, self.msg), "FIX: %s" % self.fix]


BANNED_MODEL = re.compile(r"gemini[^a-z0-9]*(3([^0-9]|$)|2[^a-z0-9]?5([^0-9]|$)|(4[^a-z0-9]*)?(hydrogen|argon))|(^|[^a-z])fable")


def is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def type_ok(v, t):
    if t == "string":
        return isinstance(v, str)
    if t == "integer":
        return is_int(v)
    if t == "number":
        return (isinstance(v, (int, float))) and not isinstance(v, bool)
    if t == "boolean":
        return isinstance(v, bool)
    if t == "array":
        return isinstance(v, list)
    if t == "object":
        return isinstance(v, dict)
    if t == "null":
        return v is None
    return False


def tname(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "boolean"
    if is_int(v):
        return "integer"
    if isinstance(v, float):
        return "number"
    return {str: "string", list: "array", dict: "object"}.get(type(v), "unknown")


def resolve(ref, root):
    if not ref.startswith("#/"):
        raise ValueError("only local refs supported: %s" % ref)
    node = root
    for part in ref[2:].split("/"):
        node = node[part]
    return node


def glob_problem(g):
    if not g.strip():
        return "empty glob"
    if g.startswith("!"):
        return "negated globs are not allowed, list only what matches"
    if g.startswith("~") or g.startswith("/"):
        return "must be repo-relative (no leading / or ~)"
    if "\\" in g:
        return "use forward slashes, no backslashes"
    if "//" in g:
        return "empty path segment (//)"
    if "***" in g:
        return "*** is not valid, use ** for any depth"
    if re.search(r"(^|/)\.\.(/|$)", g):
        return "no .. segments"
    depth = 0
    for ch in g:
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth < 0:
                return "unbalanced braces"
    if depth != 0:
        return "unbalanced braces"
    in_cls = False
    for ch in g:
        if ch == "[" and not in_cls:
            in_cls = True
        elif ch == "]" and in_cls:
            in_cls = False
    if in_cls:
        return "unclosed [ character class"
    if re.search(r"\[\]", g):
        return "empty [] character class"
    if re.search(r"\{\}", g) or re.search(r"\{,|,\}|,,", g):
        return "empty brace alternative"
    if re.search(r"[^/*]\*\*|\*\*[^/*]", g):
        return "** must be a whole path segment"
    return None


def regex_problem(r):
    try:
        re.compile(r)
    except re.error as e:
        return "does not compile (%s)" % e
    if re.search(r"\(\?P[<=>]", r):
        return "Python-only named group syntax, use (?<name>...) or no names"
    if re.search(r"\(\?[aiLmsux]+\)", r):
        return "inline flags are not portable, remove them"
    return None


def command_problem(c):
    for pat, label in FORBIDDEN_COMMAND:
        if re.search(pat, c):
            return "contains %s (Kojo never pushes, merges, tags or skips hooks from a gate command)" % label
    for pat, label in SECRET_PATTERNS:
        if re.search(pat, c):
            return "contains what looks like a secret: %s" % label
    return None


def secret_problem(s):
    for pat, label in SECRET_PATTERNS:
        if re.search(pat, s):
            return label
    return None


def banned_model_problem(m):
    return "Gemini 3, Gemini 2.5, Gemini 4 hydrogen and argon, and Fable are not allowed" if BANNED_MODEL.search(m.lower()) else None


def validate(inst, sch, path, root, errs):
    if "$ref" in sch:
        target = resolve(sch["$ref"], root)
        merged = dict(target)
        for k, v in sch.items():
            if k != "$ref":
                merged[k] = v
        sch = merged
    n0 = len(errs)

    if "type" in sch:
        ts = sch["type"] if isinstance(sch["type"], list) else [sch["type"]]
        if not any(type_ok(inst, t) for t in ts):
            want = " or ".join(ts)
            errs.append(Err(path, "expected %s, got %s" % (want, tname(inst)),
                            "set %s to a value of type %s%s" % (path, want, default_hint(sch))))
            return
    if "const" in sch and inst != sch["const"]:
        inv = sch.get("x-kojo-invariant")
        if inv:
            errs.append(Err(path, "INVARIANT violated: must be %s. %s" % (json.dumps(sch["const"]), inv),
                            "set %s to %s" % (path, json.dumps(sch["const"]))))
        else:
            errs.append(Err(path, "must be %s, got %s" % (json.dumps(sch["const"]), json.dumps(inst)),
                            "set %s to %s" % (path, json.dumps(sch["const"]))))
        return
    if "enum" in sch and inst not in sch["enum"]:
        close = difflib.get_close_matches(str(inst), [str(e) for e in sch["enum"]], n=1)
        hint = " (closest: %s)" % json.dumps(close[0]) if close else ""
        errs.append(Err(path, "%s is not allowed" % json.dumps(inst),
                        "set %s to one of %s%s" % (path, ", ".join(json.dumps(e) for e in sch["enum"]), hint)))
        return

    if isinstance(inst, str):
        if "minLength" in sch and len(inst) < sch["minLength"]:
            errs.append(Err(path, "string too short (min %d)" % sch["minLength"], "give %s at least %d characters" % (path, sch["minLength"])))
        if "maxLength" in sch and len(inst) > sch["maxLength"]:
            errs.append(Err(path, "string too long (max %d)" % sch["maxLength"], "shorten %s to %d characters or fewer" % (path, sch["maxLength"])))
        if "pattern" in sch and not re.search(sch["pattern"], inst):
            errs.append(Err(path, "%s does not match the required pattern" % json.dumps(inst),
                            "change %s to match %s%s" % (path, sch["pattern"], pattern_example(sch))))
        if sch.get("x-kojo-glob"):
            p = glob_problem(inst)
            if p:
                errs.append(Err(path, "bad glob %s: %s" % (json.dumps(inst), p), "rewrite %s as a valid repo-relative glob, for example src/**/*.ts" % path))
        if sch.get("x-kojo-model"):
            p = banned_model_problem(inst)
            if p:
                errs.append(Err(path, "model %s is banned: %s" % (json.dumps(inst), p), "set %s to an allowed model, for example claude-opus-5-6" % path))
        if sch.get("x-kojo-regex"):
            p = regex_problem(inst)
            if p:
                errs.append(Err(path, "bad regex %s: %s" % (json.dumps(inst), p), "rewrite %s as a portable ECMAScript-style regex" % path))
        if sch.get("x-kojo-command"):
            p = command_problem(inst)
            if p:
                errs.append(Err(path, "command %s" % p, "remove it from %s, or set the command to null if the gate cannot run safely" % path))
        else:
            sp = secret_problem(inst)
            if sp:
                errs.append(Err(path, "value looks like a secret (%s)" % sp, "remove it from %s. Store only env var NAMES, never values" % path))

    if isinstance(inst, (int, float)) and not isinstance(inst, bool):
        if "minimum" in sch and inst < sch["minimum"]:
            errs.append(Err(path, "%s is below the minimum %s" % (inst, sch["minimum"]), "set %s to %s or more" % (path, sch["minimum"])))
        if "maximum" in sch and inst > sch["maximum"]:
            errs.append(Err(path, "%s is above the maximum %s" % (inst, sch["maximum"]), "set %s to %s or less (limits can be tightened, never loosened)" % (path, sch["maximum"])))

    if isinstance(inst, list):
        if "minItems" in sch and len(inst) < sch["minItems"]:
            errs.append(Err(path, "needs at least %d item(s), has %d" % (sch["minItems"], len(inst)), "add the missing item(s) to %s" % path))
        if "maxItems" in sch and len(inst) > sch["maxItems"]:
            errs.append(Err(path, "has %d items, max is %d" % (len(inst), sch["maxItems"]), "remove items from %s until %d or fewer remain" % (path, sch["maxItems"])))
        if sch.get("uniqueItems"):
            seen = []
            for it in inst:
                if it in seen:
                    errs.append(Err(path, "duplicate item %s" % json.dumps(it), "remove the duplicate %s from %s" % (json.dumps(it), path)))
                    break
                seen.append(it)
        if "contains" in sch:
            sub = []
            if not any(not _errs_of(it, sch["contains"], path, root) for it in inst):
                fix = sch.get("x-kojo-contains-fix") or "add an item matching %s" % json.dumps(sch["contains"])
                errs.append(Err(path, "missing a required entry %s" % json.dumps(sch["contains"].get("const", sch["contains"])), fix))
        if "items" in sch:
            for i, it in enumerate(inst):
                validate(it, sch["items"], "%s[%d]" % (path, i), root, errs)

    if isinstance(inst, dict):
        props = sch.get("properties", {})
        if "minProperties" in sch and len(inst) < sch["minProperties"]:
            errs.append(Err(path, "needs at least %d key(s)" % sch["minProperties"], "add at least one of: %s" % ", ".join(sorted(props))))
        for req in sch.get("required", []):
            if req not in inst:
                errs.append(Err(path, "missing required key %s" % json.dumps(req),
                                "add %s to %s%s" % (json.dumps(req), path, default_hint(resolve_prop(props.get(req, {}), root)))))
        ap = sch.get("additionalProperties", True)
        pn = sch.get("propertyNames")
        for k, v in inst.items():
            sp = "%s.%s" % (path, k)
            if pn and not re.search(pn.get("pattern", ""), k):
                errs.append(Err(sp, "key name %s is not allowed" % json.dumps(k), "rename the key to match %s" % pn.get("pattern")))
            if k in props:
                validate(v, props[k], sp, root, errs)
            elif ap is False:
                close = difflib.get_close_matches(k, list(props), n=1)
                hint = " Did you mean %s?" % json.dumps(close[0]) if close else ""
                errs.append(Err(sp, "unknown key %s.%s" % (json.dumps(k), hint),
                                "remove %s or fix the spelling. Allowed keys here: %s" % (json.dumps(k), ", ".join(sorted(props)))))
            elif isinstance(ap, dict):
                validate(v, ap, sp, root, errs)

    if "if" in sch:
        cond = _errs_of(inst, sch["if"], path, root)
        branch = sch.get("then") if not cond else sch.get("else")
        if branch:
            validate(inst, branch, path, root, errs)
    for sub in sch.get("allOf", []):
        validate(inst, sub, path, root, errs)


def _errs_of(inst, sch, path, root):
    out = []
    # "if" conditions with only properties/required: required missing counts as no match
    validate(inst, sch, path, root, out)
    return out


def resolve_prop(p, root):
    return resolve(p["$ref"], root) if isinstance(p, dict) and "$ref" in p else p


def default_hint(sch):
    if isinstance(sch, dict) and "default" in sch:
        return " (default: %s)" % json.dumps(sch["default"])
    if isinstance(sch, dict) and "const" in sch:
        return " (value: %s)" % json.dumps(sch["const"])
    return ""


def pattern_example(sch):
    return ""


def effective(inst, sch, root):
    """Return a copy of inst with schema defaults filled in (objects only)."""
    if "$ref" in sch:
        sch = dict(resolve(sch["$ref"], root), **{k: v for k, v in sch.items() if k != "$ref"})
    if isinstance(inst, dict):
        out = dict(inst)
        for k, ps in sch.get("properties", {}).items():
            psr = resolve_prop(ps, root)
            if k in out:
                out[k] = effective(out[k], ps, root)
            elif "default" in psr:
                out[k] = json.loads(json.dumps(psr["default"]))
        return out
    if isinstance(inst, list) and "items" in sch:
        return [effective(i, sch["items"], root) for i in inst]
    return inst


def semantic(cfg, errs):
    """Cross-field checks the schema cannot express."""
    b = cfg.get("boundaries", {})
    if isinstance(b, dict):
        el, bl = b.get("tier0EligiblePaths"), b.get("tier0BlockedPaths")
        if isinstance(el, list) and isinstance(bl, list):
            both = sorted(set(x for x in el if isinstance(x, str)) & set(x for x in bl if isinstance(x, str)))
            for g in both:
                errs.append(Err("$.boundaries", "glob %s is in both tier0EligiblePaths and tier0BlockedPaths" % json.dumps(g),
                                "remove %s from tier0EligiblePaths (blocked always wins)" % json.dumps(g)))
    d = cfg.get("design", {})
    if isinstance(d, dict) and isinstance(d.get("viewports"), list):
        names = [v.get("name") for v in d["viewports"] if isinstance(v, dict)]
        for n in sorted(set(x for x in names if names.count(x) > 1)):
            errs.append(Err("$.design.viewports", "duplicate viewport name %s" % json.dumps(n), "give each viewport a unique name"))
    r = cfg.get("ratchet", {})
    base = r.get("baseline") if isinstance(r, dict) else None
    if isinstance(base, dict) and isinstance(base.get("counts"), dict) and isinstance(base.get("metrics"), dict):
        known = set(base["counts"]) | set(base["metrics"])
        for m in r.get("trackedMetrics", []):
            if m not in known:
                errs.append(Err("$.ratchet.trackedMetrics", "metric %s is tracked but missing from ratchet.baseline" % json.dumps(m),
                                "add %s to ratchet.baseline.metrics (or counts), or remove it from trackedMetrics" % json.dumps(m)))

def has_glob_chars(g):
    return any(c in g for c in "*?[{")


def expand_braces(g):
    m = re.search(r"\{([^{}]*)\}", g)
    if not m:
        return [g]
    out = []
    for alt in m.group(1).split(","):
        out.extend(expand_braces(g[:m.start()] + alt + g[m.end():]))
    return out


def glob_matches(root_dir, g):
    for variant in expand_braces(g):
        if globmod.glob(os.path.join(root_dir, variant), recursive=True):
            return True
        # ** at the end of a directory glob also matches the directory itself
        if variant.endswith("/**") and os.path.isdir(os.path.join(root_dir, variant[:-3])):
            return True
    return False


def check_repo_paths(cfg, root_dir, errs):
    def need_file(path, rel, label, kind="file"):
        if rel is None:
            return
        full = os.path.join(root_dir, rel)
        ok = os.path.isfile(full) if kind == "file" else os.path.isdir(full)
        if not ok:
            errs.append(Err(path, "%s %s does not exist at %s" % (label, json.dumps(rel), full),
                            "create %s, or point %s at the existing path, or set it to null if the repo has none" % (rel, path)))
    docs = cfg.get("docs", {})
    need_file("$.docs.agentsGuide", docs.get("agentsGuide"), "agent guide")
    need_file("$.docs.designGuide", docs.get("designGuide"), "design guide")
    need_file("$.docs.decisionsIndex", docs.get("decisionsIndex"), "decisions index")
    need_file("$.docs.platformLimits", docs.get("platformLimits"), "platform limits file")
    need_file("$.docs.qualityFile", docs.get("qualityFile"), "quality file")
    need_file("$.docs.prTemplate", docs.get("prTemplate"), "PR template")
    need_file("$.docs.decisionsDir", docs.get("decisionsDir"), "decisions dir", "dir")
    need_file("$.docs.proceduresDir", docs.get("proceduresDir"), "procedures dir", "dir")
    if not os.path.isfile(os.path.join(root_dir, "kojo.json")):
        errs.append(Err("$", "no kojo.json at the repo root %s" % root_dir,
                        "run: kojo-setup.sh --init (writes kojo.json at the repo root, never overwrites)"))
    if cfg.get("ratchet", {}).get("baseline") is None:
        errs.append(Err("$.ratchet.baseline", "not captured yet (null)",
                        "run: kojo-setup.sh --baseline (fills ratchet.baseline in kojo.json from the base branch tip)"))
    # globs that must match something (hard) vs may match nothing (warn)
    d = cfg.get("design", {})
    for key, lst in (("$.design.tokenSourcePaths", d.get("tokenSourcePaths")), ("$.design.componentLibraryPaths", d.get("componentLibraryPaths")),
                     ("$.boundaries.primitiveDirs", cfg.get("boundaries", {}).get("primitiveDirs"))):
        for i, g in enumerate(lst or []):
            if isinstance(g, str) and not glob_matches(root_dir, g):
                errs.append(Err("%s[%d]" % (key, i), "%s matches nothing under the repo root" % json.dumps(g),
                                "fix the path, or remove it from the list if the repo does not have it"))
    for key in ("protectedPaths", "tier0EligiblePaths", "tier0BlockedPaths"):
        for i, g in enumerate(cfg.get("boundaries", {}).get(key, []) or []):
            if isinstance(g, str) and g != "kojo.json" and not glob_matches(root_dir, g):
                errs.append(Err("$.boundaries.%s[%d]" % (key, i), "%s matches nothing right now" % json.dumps(g),
                                "fine if the area does not exist yet. Otherwise fix the glob", level="WARN"))


def run(config_path, schema_path=DEFAULT_SCHEMA, repo_root=None, print_effective=False, out=None):
    out = out or sys.stdout
    try:
        with open(schema_path) as fh:
            schema = json.load(fh)
    except Exception as e:
        out.write("ERROR schema: cannot read %s (%s)\nFIX: pass --schema pointing at kojo.schema.json\n" % (schema_path, e))
        return 2
    try:
        with open(config_path) as fh:
            cfg = json.load(fh)
    except FileNotFoundError:
        out.write("ERROR %s: file not found\nFIX: run kojo-setup.sh --init to create kojo.json at the repo root\n" % config_path)
        return 2
    except Exception as e:
        out.write("ERROR %s: not valid JSON (%s)\nFIX: fix the JSON syntax (no comments, no trailing commas)\n" % (config_path, e))
        return 1
    errs = []
    validate(cfg, schema, "$", schema, errs)
    if isinstance(cfg, dict) and not errs:
        semantic(cfg, errs)
    if repo_root and isinstance(cfg, dict) and not errs:
        check_repo_paths(cfg, repo_root, errs)
    hard = [e for e in errs if e.level == "ERROR"]
    for e in errs:
        for line in e.lines():
            out.write(line + "\n")
    if hard:
        out.write("FAIL: %d error(s), %d warning(s)\n" % (len(hard), len(errs) - len(hard)))
        return 1
    out.write("OK: %s is valid (schemaVersion %s)%s\n" % (config_path, cfg.get("schemaVersion"), "; paths checked" if repo_root else ""))
    if print_effective:
        out.write(json.dumps(effective(cfg, schema, schema), indent=2) + "\n")
    return 0


def main(argv):
    args = argv[1:]
    if args and args[0] in ("-h", "--help"):
        sys.stdout.write(__doc__)
        return 2
    cfg, schema, root, eff = None, DEFAULT_SCHEMA, None, False
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--schema" and i + 1 < len(args):
            schema = args[i + 1]; i += 2
        elif a == "--repo-root" and i + 1 < len(args):
            root = args[i + 1]; i += 2
        elif a == "--print-effective":
            eff = True; i += 1
        elif a.startswith("--"):
            sys.stdout.write("ERROR usage: unknown flag %s\nFIX: run with --help\n" % a)
            return 2
        else:
            cfg = a; i += 1
    if not cfg:
        cfg = os.path.join(root, "kojo.json") if root else "kojo.json"
    return run(cfg, schema, root, eff)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
