"""A fake gh. FAKE_GH names a JSON file: prs is the open PR list, routes are [regex, answer] pairs, first match wins.
An answer of {"seq": [...]} moves on by one per call, {"http": n} fails like that status, and text prints as is. No match fails, like a refused call. Every call is logged."""
import json, os, re, subprocess, sys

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
if "--help" in argv:
    sys.exit(print("--allow-escape-sequences"))
if argv[:2] == ["pr", "list"] and "prs" in state:
    answer = [p for p in state["prs"] if opt("--head") in (None, p["headRefName"])]
else:
    rx, answer = next(((r, a) for r, a in state.get("routes", []) if re.search(r, line)), (None, None))
    if rx is None:
        sys.exit("fake gh: refused: " + line)
    if isinstance(answer, dict) and "seq" in answer:
        answer = answer["seq"][min(sum(1 for b in before if re.search(rx, b)), len(answer["seq"]) - 1)]
if isinstance(answer, dict) and "http" in answer:
    sys.exit("gh: refused (HTTP %d)" % answer["http"])
if "\x1b" in str(answer) and "--allow-escape-sequences" not in argv:
    sys.exit("the response contains terminal escape sequences")
if opt("--jq"):
    sys.exit(subprocess.run(["jq", "-rc", opt("--jq")], input=json.dumps(answer), text=True).returncode)
print(answer if isinstance(answer, str) else json.dumps(answer))
