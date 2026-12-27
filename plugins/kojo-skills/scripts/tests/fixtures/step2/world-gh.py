"""A fake gh with a memory. FAKE_GH names a JSON world. A posted or edited comment stays, and an unknown path is a 404."""
import json, os, re, subprocess, sys

path, argv = os.environ["FAKE_GH"], sys.argv[1:]
w = json.load(open(path))
opt = lambda name: argv[argv.index(name) + 1] if name in argv else None
with open(path + ".log", "a") as log:
    log.write(" ".join(argv).replace("\n", " ") + "\n")
target = next((x for x in argv if x.startswith("repos/")), argv[1]).removeprefix("repos/o/r").split("?")[0]
if argv[:2] == ["pr", "view"]:
    answer = next(p for p in w["prs"] if p["number"] == int(argv[2]))
elif argv[:2] == ["pr", "list"]:
    answer = [p for p in w["prs"] if p["state"] == "OPEN" and opt("--head") in (None, p["headRefName"]) and opt("--base") in (None, p["baseRefName"])]
elif opt("-X") == "DELETE":
    answer = w["comments"].pop(int(target.rsplit("/", 1)[1]) - 1)
    json.dump(w, open(path, "w"))
elif "--input" in argv:
    body = json.load(sys.stdin)["body"]
    if opt("-X") == "POST":
        w["comments"].append({"id": len(w["comments"]) + 1, "body": body, "user": {"login": w["login"]}})
    else:
        w["comments"][int(target.rsplit("/", 1)[1]) - 1]["body"] = body
    json.dump(w, open(path, "w"))
    answer = w["comments"][-1]
elif "--help" in argv:
    sys.exit(print("--allow-escape-sequences"))
elif target.endswith("/comments"):
    answer = w["comments"]
elif target.endswith("/statuses"):
    answer = w["statuses"].get(target.split("/")[2], [])
elif target.endswith("/files") or "/compare/" in target:
    files = [{"filename": f} for f in w["files"]]
    answer = files if target.endswith("/files") else {"files": files, "behind_by": 0}
elif target.endswith("/kojo-ready.yml/runs"):
    answer = {"workflow_runs": [{"id": i} for i in range(len(w["runs"]))]}
elif target.startswith("/actions/"):
    n = int(re.search(r"\d+", target)[0])
    job = {"id": n, "run_id": n, "name": "kojo-ready", "status": "completed", "conclusion": "success", "html_url": "https://github.com/o/r/actions/runs/%d/job/%d" % (n, n)}
    answer = w["runs"][n]["log"] if target.endswith("/logs") else {"jobs": [job]} if target.endswith("/jobs") else job if "/jobs/" in target else {
        "path": ".github/workflows/kojo-ready.yml", "event": w["runs"][n].get("event", "status"), "head_branch": "main"}
elif target in w["api"]:
    answer = w["api"][target]
else:
    sys.exit("gh: Not Found (HTTP 404)")
if opt("--jq"):
    sys.exit(subprocess.run(["jq", "-rc", opt("--jq")], input=json.dumps(answer), text=True).returncode)
print(answer if isinstance(answer, str) else json.dumps(answer))
