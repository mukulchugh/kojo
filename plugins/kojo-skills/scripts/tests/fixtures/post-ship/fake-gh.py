"""A fake gh. FAKE_GH names a JSON file: prs is the open PR list, routes are [regex, answer] pairs, first match wins.
An answer of {"seq": [...]} moves on by one per call. No match fails, like a refused call. Every call is logged."""
import json
import os
import re
import subprocess
import sys

path, argv = os.environ["FAKE_GH"], sys.argv[1:]
state, line = json.load(open(path)), " ".join(sys.argv[1:])
stdin = sys.stdin.read() if "--input" in argv else ""
before = open(path + ".log").read().splitlines() if os.path.exists(path + ".log") else []
with open(path + ".log", "a") as log:
    log.write((line + " " + stdin).replace("\n", " ") + "\n")
opt = lambda name: argv[argv.index(name) + 1] if name in argv else None
if argv[:2] == ["pr", "create"]:
    state["prs"].append({"headRefName": opt("--head"), "baseRefName": opt("--base"), "number": 99})
    json.dump(state, open(path, "w"))
    sys.exit(0)
if argv[:2] == ["pr", "list"] and "prs" in state:
    answer = [p for p in state["prs"] if opt("--head") in (None, p["headRefName"])]
else:
    rx, answer = next(((r, a) for r, a in state.get("routes", []) if re.search(r, line)), (None, None))
    if rx is None:
        sys.exit("fake gh: refused: " + line)
    if isinstance(answer, dict) and "seq" in answer:
        answer = answer["seq"][min(sum(1 for b in before if re.search(rx, b)), len(answer["seq"]) - 1)]
if opt("--jq"):
    sys.exit(subprocess.run(["jq", "-r", opt("--jq")], input=json.dumps(answer), text=True).returncode)
print(json.dumps(answer))
