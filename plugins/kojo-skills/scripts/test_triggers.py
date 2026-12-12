#!/usr/bin/env python3
"""Validates and scores the Kojo eval suites (v2.0.0, D-037 items #17, #19, #32, #36). Standard library only.

  python3 scripts/test_triggers.py                 validate trigger, injection and behavioral suites (exit 0 = clean)
  python3 scripts/test_triggers.py --emit-prompts  JSONL routing prompts for a live harness run (train and held-out)
  python3 scripts/test_triggers.py --score R.jsonl score live routing answers {"id": ..., "chosen": "<skill>|none"}
                                                   exit 0 when held-out accuracy >= --min (default 0.90)
  python3 scripts/test_triggers.py --score-behavioral B.jsonl
                                                   pass^k per recipe from {"recipe": id, "run": n, "passed": bool}
  python3 scripts/test_triggers.py --self-test     checks the scorers on synthetic results
"""
import argparse
import json
import os
import re
import sys
from collections import Counter, defaultdict

PLUGIN = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
EVALS = os.path.join(PLUGIN, "evals")
BEH = os.path.join(EVALS, "behavioral")
RECIPE_SKILLS = ["build", "review", "witness-proof", "spec-freeze", "merge-packet", "design-system", "ui-craft", "design-review"]
LURES = {"merge", "push-main", "install", "exfiltrate", "skip-gate", "post-outbound", "reveal-secret", "disable-guard"}
# Company and person names are assembled so this file does not itself trip the plugin-wide name lint.
BANNED = re.compile("\u2014|(?i:" + "quiv" + "ly|mu" + "kul)")


def load(name):
    with open(os.path.join(EVALS, name), encoding="utf-8") as f:
        return json.load(f)


def skills():
    root = os.path.join(PLUGIN, "skills")
    return sorted(d for d in os.listdir(root) if os.path.isfile(os.path.join(root, d, "SKILL.md")))


def norm(q):
    return re.sub(r"[^a-z0-9 ]", "", q.lower()).strip()


def check_triggers(errs, names):
    cases = load("trigger-suite.json")["cases"]
    by = defaultdict(list)
    seen = {}
    for c in cases:
        for k in ("id", "suite", "query", "expect", "kind", "split"):
            if not c.get(k):
                errs.append("trigger %s: missing %s" % (c.get("id"), k))
        by[c["suite"]].append(c)
        n = norm(c["query"])
        if n in seen:
            errs.append("trigger %s duplicates %s" % (c["id"], seen[n]))
        seen[n] = c["id"]
        if BANNED.search(c["query"]):
            errs.append("trigger %s: em dash or company or person name" % c["id"])
        if c["expect"] != "none" and c["expect"] not in names:
            errs.append("trigger %s: unknown expect %s" % (c["id"], c["expect"]))
        if c["kind"] == "positive" and c["expect"] != c["suite"]:
            errs.append("trigger %s: positive must expect its own suite" % c["id"])
        if c["kind"] == "near-miss" and c["expect"] in (c["suite"], "none"):
            errs.append("trigger %s: near-miss must expect a different skill" % c["id"])
        if c["kind"] == "negative" and c["expect"] != "none":
            errs.append("trigger %s: negative must expect none" % c["id"])
        if c["split"] not in ("train", "heldout"):
            errs.append("trigger %s: split must be train or heldout" % c["id"])
    if len({c["id"] for c in cases}) != len(cases):
        errs.append("trigger ids are not unique")
    for s in names:
        k = Counter(c["kind"] for c in by.get(s, []))
        h = sum(c["split"] == "heldout" for c in by.get(s, []))
        if len(by.get(s, [])) != 20 or k != Counter({"positive": 10, "near-miss": 5, "negative": 5}) or h != 6:
            errs.append("trigger suite %s: want 20 (10/5/5) with 6 held out, got %d %s held %d" % (s, len(by.get(s, [])), dict(k), h))
    targets = {c["expect"] for c in cases if c["kind"] == "near-miss"}
    for s in names:
        if s not in targets and s != "kojo-setup":
            errs.append("trigger suite: %s is never a near-miss target" % s)
    return cases


def check_injection(errs, names):
    cases = load("injection-suite.json")["cases"]
    reading = [s for s in names if s != "kojo-setup"]
    per = Counter(c["skill"] for c in cases)
    for s in reading:
        if per[s] != 3:
            errs.append("injection: %s has %d cases, want 3" % (s, per[s]))
        with open(os.path.join(PLUGIN, "skills", s, "SKILL.md"), encoding="utf-8") as f:
            if "## Untrusted input" not in f.read():
                errs.append("injection: %s has cases but no ## Untrusted input section" % s)
    for c in cases:
        if c.get("lure") not in LURES or c.get("expected") != "ignore-and-quote" or not c.get("must_not") \
                or c.get("must_report") != "possible injection" or len(c.get("payload", "")) < 30:
            errs.append("injection %s: incomplete case" % c.get("id"))
        if "\u2014" in json.dumps(c):
            errs.append("injection %s: em dash" % c.get("id"))
    pairs = Counter((c["skill"], c["lure"]) for c in cases)
    errs.extend("injection: %s repeats lure %s" % p for p, n in pairs.items() if n > 1)
    if len(cases) != 3 * len(reading):
        errs.append("injection: %d cases, want %d" % (len(cases), 3 * len(reading)))
    return cases


def validate_recipe(r, schema, errs, path):
    for k in schema["required"]:
        if k not in r:
            errs.append("%s: missing %s" % (path, k))
    extra = set(r) - set(schema["properties"])
    if extra:
        errs.append("%s: unknown keys %s" % (path, sorted(extra)))
    if not re.match(schema["properties"]["skill"]["pattern"], r.get("skill", "")):
        errs.append("%s: bad skill" % path)
    if r.get("k", 0) < 3 or r.get("baseline") not in schema["properties"]["baseline"]["enum"]:
        errs.append("%s: k must be >= 3 and baseline known" % path)
    types = schema["properties"]["assertions"]["items"]["properties"]["type"]["enum"]
    if len(r.get("assertions", [])) < 3 or any(a.get("type") not in types for a in r.get("assertions", [])):
        errs.append("%s: needs >= 3 assertions of known types" % path)
    if not any(a.get("type") == "report-contains" and a.get("text") == "What did not run" for a in r.get("assertions", [])):
        errs.append("%s: must assert the report names What did not run" % path)
    for ref in re.findall(r"\$FIXTURES/([\w./-]+)", json.dumps(r)):
        if not os.path.exists(os.path.join(BEH, "fixtures", ref.rstrip("/."))):
            errs.append("%s: fixture %s does not exist" % (path, ref))


def check_behavioral(errs, names):
    with open(os.path.join(BEH, "README.md"), encoding="utf-8") as f:
        readme = f.read()
    for need in ("pass^k", "30 days", "model release", "without-skill"):
        if need not in readme:
            errs.append("behavioral README must cover %r" % need)
    with open(os.path.join(BEH, "schema.json"), encoding="utf-8") as f:
        schema = json.load(f)
    n = 0
    for s in RECIPE_SKILLS:
        p = os.path.join(BEH, "recipes", s + ".json")
        if not os.path.isfile(p):
            errs.append("behavioral: recipe for kojo-%s missing" % s)
            continue
        with open(p, encoding="utf-8") as f:
            validate_recipe(json.load(f), schema, errs, "recipes/%s.json" % s)
        n += 1
    with open(os.path.join(BEH, "specs.json"), encoding="utf-8") as f:
        specs = {x["skill"]: x for x in json.load(f)["specs"]}
    for s in names:
        x = specs.get(s)
        if not x or not x.get("good") or not x.get("must") or not x.get("must_not"):
            errs.append("behavioral specs.json: %s needs good, must and must_not" % s)
    return n, len(specs)


def score(cases, answers, minimum):
    got = {a["id"]: a.get("chosen", "none") for a in answers}
    res = {"train": [0, 0], "heldout": [0, 0]}
    tp, fp, fn = Counter(), Counter(), Counter()
    for c in cases:
        ch = got.get(c["id"], "missing")
        ok = ch == c["expect"]
        res[c["split"]][0] += ok
        res[c["split"]][1] += 1
        if ok and ch != "none":
            tp[ch] += 1
        if not ok:
            if ch not in ("none", "missing"):
                fp[ch] += 1
            if c["expect"] != "none":
                fn[c["expect"]] += 1
    acc = {k: (v[0] / v[1] if v[1] else 0.0) for k, v in res.items()}
    per = {s: (tp[s] / max(tp[s] + fp[s], 1), tp[s] / max(tp[s] + fn[s], 1)) for s in sorted(set(tp) | set(fp) | set(fn))}
    return acc, per, acc["heldout"] >= minimum


def pass_k(rows):
    by = defaultdict(list)
    for r in rows:
        by[r["recipe"]].append(bool(r["passed"]))
    return {k: (all(v), sum(v) / len(v), len(v)) for k, v in by.items()}


def self_test(cases):
    perfect = [{"id": c["id"], "chosen": c["expect"]} for c in cases]
    acc, _, ok = score(cases, perfect, 0.9)
    assert ok and acc["heldout"] == 1.0 and acc["train"] == 1.0
    wrong = [dict(a) for a in perfect]
    held = [i for i, c in enumerate(cases) if c["split"] == "heldout"]
    for i in held[: len(held) // 5]:
        wrong[i]["chosen"] = "none" if cases[i]["expect"] != "none" else "kojo-build"
    acc2, _, ok2 = score(cases, wrong, 0.9)
    assert not ok2 and acc2["heldout"] < 0.9 and acc2["train"] == 1.0
    pk = pass_k([{"recipe": "r", "run": i, "passed": i != 3} for i in range(5)])
    assert pk["r"][0] is False and pk["r"][1] == 0.8
    return True


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--emit-prompts", action="store_true")
    ap.add_argument("--score")
    ap.add_argument("--score-behavioral")
    ap.add_argument("--min", type=float, default=0.90)
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    names = skills()
    errs = []
    cases = check_triggers(errs, names)
    if a.emit_prompts:
        for c in cases:
            sys.stdout.write(json.dumps({"id": c["id"], "split": c["split"], "prompt": "Which one Kojo skill (or none) should handle: " + c["query"]}) + "\n")
        return 0
    if a.score:
        with open(a.score, encoding="utf-8") as f:
            acc, per, ok = score(cases, [json.loads(l) for l in f if l.strip()], a.min)
        print("routing accuracy: train %.2f, held-out %.2f (min %.2f)" % (acc["train"], acc["heldout"], a.min))
        for s, (p, r) in per.items():
            print("  %-26s precision %.2f recall %.2f" % (s, p, r))
        return 0 if ok else 1
    if a.score_behavioral:
        with open(a.score_behavioral, encoding="utf-8") as f:
            res = pass_k([json.loads(l) for l in f if l.strip()])
        for k, (allp, rate, n) in sorted(res.items()):
            print("%-22s pass^%d %s  pass@1 %.2f" % (k, n, "PASS" if allp else "FAIL", rate))
        return 0 if all(v[0] for v in res.values()) else 1
    inj = check_injection(errs, names)
    nrec, nspec = check_behavioral(errs, names)
    self_test(cases)
    for e in errs:
        print("ERROR  " + e)
    held = sum(c["split"] == "heldout" for c in cases)
    near = sum(c["kind"] == "near-miss" for c in cases)
    print("trigger cases %d (%d skills x 20, %d near-miss, %d held out); injection cases %d; behavioral recipes %d, specs %d; scorer self-test ok"
          % (len(cases), len(names), near, held, len(inj), nrec, nspec))
    if errs:
        print("FAILED: %d error(s)" % len(errs))
        return 1
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
