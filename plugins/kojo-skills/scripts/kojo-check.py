#!/usr/bin/env python3
"""kojo-check: deterministic Kojo gates. Standard library only. Read-only.

Every subcommand prints plain lines and exits with a fixed code, so a station
can branch on the code instead of judging prose. Nothing here merges, pushes,
labels or writes to Linear.

  branch-name NAME [--key KEY]          0 valid, 1 invalid           (naming rule)
  fresh [--base staging] [--no-fetch]   0 contains latest base, 10 stale (G1)
  slice-size [--base REF] [--cap 1000]  0 under cap, 12 over cap      (G9)
  tier0 [--base REF]                    0 tier:0, 13 not tier:0       (G7)
  hash spec|contract FILE               0, prints sha256              (G8)
  failsig --card C --sha S --check N --status X [--log F] [--state F] [--record]
                                        0 new, 20 already sent        (G3)
  ready --pr N --sha S [--critic-sha S] [--witness-sha S] [--sentinel-sha S]
                                        0 ready, 1 not ready, 3 unknown (G1)
  watch --pr N [--interval 10] [--no-checks-after 120] [--timeout 3600]
                                        0 green, 2 review, 3 checks failed or none,
                                        4 head changed, 5 conflict, 6 timeout,
                                        7 PR closed or merged          (G2)
  pr-body FILE [--docs] [--max-lines 40]  0 ok, 14 missing parts      (G8, G11, D-036)

v2.0.0 (D-037, D-038):
  ratchet [--base REF] [--baseline F] [--write-baseline F]
                                        0 clean, 21 worse: new skip/only, @ts-ignore, untracked
                                        @ts-expect-error, lint disable, deleted tests, loosened
                                        thresholds, or counts above .kojo/ratchet-baseline.json (#4)
  scope [--spec FILE] [--allowed GLOB]... [--base REF]
                                        0 inside allowed paths, 15 drift or unknown (#12, #29)
  flaky [--runs 20] -- CMD              0 no failures, 22 prints the fail rate k/N  (#15)
  cap --station S --state F [--cap 3] [--record]
                                        0 under the daily cap (Asia/Calcutta), 16 at cap (#14)
  dryrun --state F [--record --card C --result PASS|FAIL --human-fixes N]
                                        0 last 5 manual cards clean, 17 hold the relay (#38)
  unused --log F [--days 30]            0 all used, 18 retirement proposals, 3 unknown (#33)
  tokens [--base REF]                   0 clean, 19 raw colors, undocumented arbitrary values,
                                        transition-all, outline without focus, plus banned imports
                                        and allowlists from .kojo/design.json; values written in
                                        DESIGN.md are allowed (D-038)

Every failing gate prints a "FIX:" line with the exact next step (#30).

Unknown is never a pass: any error in a gate returns the failing code.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import time

EM = "\u2014"
BRANCH = r"^kojo/(?P<key>[A-Z][A-Z0-9]{1,9})-(?P<id>[0-9]+)-(?:proto-)?[a-z0-9]+(?:-[a-z0-9]+)*$"
EXCLUDED = re.compile(
    r"(^|/)(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|bun\.lockb?|Cargo\.lock|go\.sum|poetry\.lock|uv\.lock|Gemfile\.lock|composer\.lock)$"
    r"|\.min\.(js|css)$|(^|/)(dist|build|__generated__|generated)/|\.generated\.|\.snap$"
)
TIER0_RULES = [
    ("under 1,000 changed lines", None),
    ("no protobuf change", re.compile(r"\.proto$")),
    ("no DB migration", re.compile(r"(^|/)(migrations?|migrate)/|\.sql$|(^|/)schema\.prisma$|(^|/)drizzle/", re.I)),
    ("no infra or CI config change", re.compile(
        r"^\.github/|(^|/)Dockerfile|docker-compose|\.tf$|\.tfvars$|(^|/)(infra|terraform|k8s|helm|deploy|\.circleci)/"
        r"|(^|/)vercel\.json$|(^|/)\.gitlab-ci\.yml$|(^|/)netlify\.toml$|(^|/)fly\.toml$", re.I)),
    ("no auth logic change", re.compile(
        r"(^|/)(auth|authn|authz|oauth|sso|session|sessions|permissions?|rbac|acl)([/._-]|$)|(^|/)middleware\.[jt]sx?$|jwt|workos|clerk", re.I)),
    ("no audit or monitoring change", re.compile(
        r"(^|/)(audit|monitoring|monitor|telemetry|observability|tracing|alerts?)([/._-]|$)|otel|opentelemetry|posthog|langfuse", re.I)),
]


def out(msg):
    print(msg)


def fix(cmd):
    """Every failing gate prints one exact next step (#30)."""
    print("FIX:  " + cmd)


def git(*args, check=True):
    r = subprocess.run(["git", *args], capture_output=True, text=True)
    if check and r.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (" ".join(args), r.stderr.strip()))
    return r


def gh_json(args):
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError("gh %s failed: %s" % (" ".join(args[:3]), r.stderr.strip()[:200]))
    return json.loads(r.stdout or "null")


# ---------- naming and freshness ----------

def cmd_branch_name(a):
    m = re.match(BRANCH, a.name)
    if not m:
        out("FAIL  %s does not match kojo/<KEY>-<id>-<slug> (lowercase slug, KEY uppercase)" % a.name)
        fix("git branch -m kojo/%s-<id>-<lowercase-slug>" % (a.key or "<KEY>"))
        return 1
    slug = a.name[len("kojo/%s-%s-" % (m["key"], m["id"])):]
    if len(slug) > 40:
        out("FAIL  slug is %d chars, keep it under 40" % len(slug))
        fix("git branch -m kojo/%s-%s-<shorter-slug>" % (m["key"], m["id"]))
        return 1
    if a.key and m["key"] != a.key:
        out("FAIL  team key %s, expected %s (from .kojo/kojo.json)" % (m["key"], a.key))
        fix("git branch -m %s" % a.name.replace("kojo/%s-" % m["key"], "kojo/%s-" % a.key, 1))
        return 1
    out("OK    %s" % a.name)
    return 0


def cmd_fresh(a):
    try:
        if not a.no_fetch:
            git("fetch", "--quiet", a.remote, a.base)
        base = git("rev-parse", "%s/%s" % (a.remote, a.base)).stdout.strip()
        head = git("rev-parse", "HEAD").stdout.strip()
    except RuntimeError as e:
        out("STALE unknown: %s" % e)
        fix("git fetch %s %s && git rev-parse %s/%s" % (a.remote, a.base, a.remote, a.base))
        return 10
    r = git("merge-base", "--is-ancestor", base, head, check=False)
    if r.returncode == 0:
        out("OK    HEAD %s contains %s/%s %s" % (head[:12], a.remote, a.base, base[:12]))
        return 0
    out("STALE HEAD %s is missing %s/%s %s. Rebase on it; every gate reruns." % (head[:12], a.remote, a.base, base[:12]))
    fix("git fetch %s %s && git rebase %s/%s && git push --force-with-lease" % (a.remote, a.base, a.remote, a.base))
    return 10


# ---------- size and tier ----------

def changed(base):
    mb = git("merge-base", base, "HEAD").stdout.strip()
    rows = []
    for line in git("diff", "--numstat", mb, "HEAD").stdout.splitlines():
        parts = line.split("\t")
        if len(parts) != 3:
            continue
        add, rem, path = parts
        n = 0 if add == "-" else int(add) + int(rem)
        rows.append((path, n))
    return rows


def counted_lines(rows):
    return sum(n for p, n in rows if not EXCLUDED.search(p))


def cmd_slice_size(a):
    try:
        rows = changed(a.base)
    except RuntimeError as e:
        out("OVER  unknown size: %s" % e)
        fix("git fetch origin staging && kojo-check.py slice-size --base %s" % a.base)
        return 12
    total = counted_lines(rows)
    skipped = [p for p, _ in rows if EXCLUDED.search(p)]
    out("lines %d (cap %d; %d generated or lockfile paths excluded)" % (total, a.cap, len(skipped)))
    if total > a.cap:
        out("OVER  ask Spec to split with kojo-card-split before pushing on")
        fix("stop pushing; post 'slice is %d lines, cap %d' on the card and set station:spec for kojo-card-split" % (total, a.cap))
        return 12
    out("OK    under the slice cap")
    return 0


def cmd_tier0(a):
    try:
        rows = changed(a.base)
    except RuntimeError as e:
        out("tier:1  unknown (%s). Unknown is never tier:0." % e)
        fix("git fetch origin staging && kojo-check.py tier0 --base %s" % a.base)
        return 13
    if not rows:
        out("tier:1  empty diff. Unknown is never tier:0.")
        fix("commit the change first, then rerun kojo-check.py tier0")
        return 13
    paths = [p for p, _ in rows]
    misses = []
    for label, rx in TIER0_RULES:
        if rx is None:
            total = counted_lines(rows)
            ok = total < 1000
            detail = "%d lines" % total
        else:
            hits = [p for p in paths if rx.search(p)]
            ok = not hits
            detail = ", ".join(hits[:5]) or "none"
        out("%s  %s (%s)" % ("pass" if ok else "MISS", label, detail))
        if not ok:
            misses.append(label)
    if misses:
        out("tier:1  %d of 6 failed. Owner review required." % len(misses))
        fix("gh pr edit <n> --add-label tier:1 (never tier:0) and list the MISS lines in the merge packet")
        return 13
    out("tier:0  all 6 confirmed by code")
    return 0


# ---------- hashes ----------

def norm(text):
    return "\n".join(l.rstrip() for l in text.replace("\r\n", "\n").split("\n")).strip() + "\n"


def spec_hash_input(text):
    lines = text.replace("\r\n", "\n").split("\n")
    for i, l in enumerate(lines):
        if l.startswith("**Spec hash:**"):
            return norm("\n".join(lines[i + 1:]))
    raise ValueError("no **Spec hash:** line")


def contract_hash_input(text):
    m = re.search(r"<!-- contract:begin -->\n(.*?)<!-- contract:end -->", text.replace("\r\n", "\n"), re.S)
    if not m:
        raise ValueError("no <!-- contract:begin --> ... <!-- contract:end --> block")
    return norm(m.group(1))


def cmd_hash(a):
    try:
        text = open(a.file, encoding="utf-8").read()
        body = spec_hash_input(text) if a.kind == "spec" else contract_hash_input(text)
    except (OSError, ValueError) as e:
        out("FAIL  %s" % e)
        fix("add a **Spec hash:** line above the body" if a.kind == "spec" else "wrap the criteria table in <!-- contract:begin --> and <!-- contract:end --> lines")
        return 1
    out("sha256:%s" % hashlib.sha256(body.encode("utf-8")).hexdigest())
    return 0


# ---------- failure signature dedup ----------

def cmd_failsig(a):
    tail = ""
    if a.log:
        try:
            lines = [l for l in open(a.log, encoding="utf-8", errors="replace").read().splitlines() if l.strip()]
        except OSError as e:
            out("FAIL  %s" % e)
            fix("save the CI log to a file and pass --log <file>")
            return 1
        # Drop timestamps and durations so reruns of the same failure match.
        lines = [re.sub(r"\d{4}-\d\d-\d\dT[\d:.]+Z?|\b\d+(\.\d+)?m?s\b", "", l) for l in lines[-20:]]
        tail = "\n".join(lines)
    sig = hashlib.sha256("\x1f".join([a.check, a.sha, a.status, tail]).encode()).hexdigest()[:16]
    key = "%s:%s:%s" % (a.card, a.sha, sig)
    seen = set()
    if a.state and os.path.exists(a.state):
        seen = set(open(a.state, encoding="utf-8").read().split())
    if key in seen:
        out("SEEN  %s (same failure already sent; do not wake Maker)" % key)
        fix("do nothing until a new commit or a changed log tail; the 3 [ci-fix] cap still counts")
        return 20
    if a.record:
        if not a.state:
            out("FAIL  --record needs --state")
            fix("rerun with --state $HOME/.kojo/failsig.state --record")
            return 1
        os.makedirs(os.path.dirname(os.path.abspath(a.state)), exist_ok=True)
        with open(a.state, "a", encoding="utf-8") as f:
            f.write(key + "\n")
        out("SAVED %s" % key)
        return 0
    out("NEW   %s (send it, then rerun with --record)" % key)
    return 0


# ---------- PR readiness and shepherd ----------

def dedupe_checks(rollup):
    latest = {}
    for c in rollup or []:
        name = c.get("name") or c.get("context") or "?"
        stamp = c.get("completedAt") or c.get("startedAt") or c.get("createdAt") or ""
        if name not in latest or stamp >= latest[name][0]:
            latest[name] = (stamp, c)
    return {n: v[1] for n, v in latest.items()}


def check_state(c):
    """Return 'pass', 'fail' or 'pending' for one check run or status context."""
    if c.get("__typename") == "StatusContext" or ("state" in c and "conclusion" not in c):
        s = (c.get("state") or "").upper()
        return {"SUCCESS": "pass", "FAILURE": "fail", "ERROR": "fail"}.get(s, "pending")
    if (c.get("status") or "").upper() != "COMPLETED":
        return "pending"
    concl = (c.get("conclusion") or "").upper()
    if concl in ("SUCCESS", "NEUTRAL", "SKIPPED"):
        return "pass"
    return "fail"


PR_FIELDS = "headRefOid,baseRefName,mergeable,statusCheckRollup,labels,state,reviews,number"


def pr_view(a):
    args = ["pr", "view", str(a.pr), "--json", PR_FIELDS]
    if a.repo:
        args += ["-R", a.repo]
    return gh_json(args)


def unresolved_threads(a):
    repo = a.repo or gh_json(["repo", "view", "--json", "nameWithOwner"])["nameWithOwner"]
    owner, name = repo.split("/", 1)
    q = ("query($o:String!,$n:String!,$p:Int!){repository(owner:$o,name:$n){pullRequest(number:$p)"
         "{reviewThreads(first:100){nodes{isResolved}}}}}")
    d = gh_json(["api", "graphql", "-f", "query=" + q, "-F", "o=" + owner, "-F", "n=" + name, "-F", "p=%s" % a.pr])
    nodes = d["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"]
    return repo, sum(1 for n in nodes if not n["isResolved"])


READY_FIXES = [
    ("PR is", "reopen or pick the open PR for this card"),
    ("SHA", "rerun every gate on the current head: gh pr view {pr} --json headRefOid"),
    ("base is", "gh pr edit {pr} --base {base}"),
    ("branch is", "git fetch origin {base} && git rebase origin/{base} && git push --force-with-lease"),
    ("mergeable", "rebase on origin/{base} and resolve conflicts by intent"),
    ("no checks", "kojo-check.py watch --pr {pr} (wait for checks; none after 120s is a failure)"),
    ("check ", "kojo-check.py watch --pr {pr}, then fix the failing check (3 [ci-fix] cap)"),
    ("unresolved", "resolve or answer each review thread, then rerun ready"),
    ("stop flag", "wait: only the owner clears kojo:stop"),
    ("Critic", "run kojo-review on the head SHA"),
    ("Witness", "run kojo-witness-proof on the head SHA"),
    ("Sentinel", "run the Sentinel pass (kojo-review) on the head SHA"),
]


def ready_fix(reason, a):
    for prefix, f in READY_FIXES:
        if reason.startswith(prefix):
            return f.format(pr=a.pr, base=a.base)
    return "rerun kojo-check.py ready after fixing: " + reason


def cmd_ready(a):
    reasons = []
    try:
        pr = pr_view(a)
        repo, open_threads = unresolved_threads(a)
        behind = gh_json(["api", "repos/%s/compare/%s...%s" % (repo, a.base, a.sha)]).get("behind_by")
    except (RuntimeError, KeyError, TypeError, ValueError) as e:
        out("UNKNOWN %s. Unknown counts as not ready." % e)
        fix("gh auth status && gh pr view %s --json headRefOid,state" % a.pr)
        return 3
    if pr.get("state") != "OPEN":
        reasons.append("PR is %s" % pr.get("state"))
    if pr.get("headRefOid") != a.sha:
        reasons.append("SHA %s is not the head (%s)" % (a.sha[:12], (pr.get("headRefOid") or "?")[:12]))
    if pr.get("baseRefName") != a.base:
        reasons.append("base is %s, not %s" % (pr.get("baseRefName"), a.base))
    if behind != 0:
        reasons.append("branch is %s commits behind %s" % (behind, a.base))
    if pr.get("mergeable") != "MERGEABLE":
        reasons.append("mergeable is %s" % pr.get("mergeable"))
    checks = dedupe_checks(pr.get("statusCheckRollup"))
    if not checks:
        reasons.append("no checks reported")
    for n, c in sorted(checks.items()):
        st = check_state(c)
        if st != "pass":
            reasons.append("check %s is %s" % (n, st))
    if open_threads:
        reasons.append("%d unresolved review threads" % open_threads)
    labels = {l.get("name") for l in pr.get("labels") or []}
    if a.stop_label in labels:
        reasons.append("stop flag %s is set" % a.stop_label)
    for gate, val, required in (("Critic proceed", a.critic_sha, True),
                                ("Witness PASS", a.witness_sha, True),
                                ("Sentinel clear", a.sentinel_sha, a.flagged)):
        if required and val != a.sha:
            reasons.append("%s is on %s, not the head" % (gate, (val or "none")[:12]))
    if reasons:
        out("NOT READY")
        for r in reasons:
            out("  - " + r)
        for r in reasons:
            fix(ready_fix(r, a))
        return 1
    out("READY %s on %s: head, base, fresh, green, no threads, no conflict, no stop flag, gates on SHA" % (a.sha[:12], a.base))
    return 0


def cmd_watch(a):
    start = time.time()
    first = None
    seen_reviews = None
    while True:
        try:
            pr = pr_view(a)
        except (RuntimeError, ValueError) as e:
            out("ERROR %s" % e)
            fix("gh auth status && gh pr view %s" % a.pr)
            return 3
        head = pr.get("headRefOid")
        first = first or a.sha or head
        if pr.get("state") in ("MERGED", "CLOSED"):
            out("EXIT 7 PR is %s" % pr["state"])
            fix("post a needs-owner note on the card: the PR was %s outside Kojo" % pr["state"].lower())
            return 7
        if head != first:
            out("EXIT 4 head moved %s -> %s. Restart every gate." % (first[:12], (head or "?")[:12]))
            fix("kojo-check.py watch --pr %s --sha %s" % (a.pr, head))
            return 4
        if pr.get("mergeable") == "CONFLICTING":
            out("EXIT 5 merge conflict. Rebase on latest staging by intent.")
            fix("git fetch origin staging && git rebase origin/staging (resolve by intent) && git push --force-with-lease")
            return 5
        reviews = [r for r in pr.get("reviews") or [] if r.get("state") in ("CHANGES_REQUESTED", "COMMENTED")]
        ids = {r.get("id") or r.get("submittedAt") for r in reviews}
        if seen_reviews is None:
            seen_reviews = ids if not a.include_existing_reviews else set()
        if ids - seen_reviews:
            out("EXIT 2 new review feedback (%d). Counts toward the 3-round cap." % len(ids - seen_reviews))
            fix("gh pr view %s --comments, fix each finding, push, rerun watch" % a.pr)
            return 2
        checks = dedupe_checks(pr.get("statusCheckRollup"))
        states = {n: check_state(c) for n, c in checks.items()}
        failed = sorted(n for n, s in states.items() if s == "fail")
        if failed:
            out("EXIT 3 checks failed: %s. Counts toward the 3 [ci-fix] cap." % ", ".join(failed))
            fix("gh pr checks %s, then kojo-check.py failsig before fixing" % a.pr)
            return 3
        if not checks and time.time() - start >= a.no_checks_after:
            out("EXIT 3 no checks after %ds" % a.no_checks_after)
            fix("gh pr checks %s; if CI never started, post needs-owner (workflows are owner-only)" % a.pr)
            return 3
        if checks and all(s == "pass" for s in states.values()):
            out("EXIT 0 all %d checks green on %s. Hand off; never merge." % (len(checks), head[:12]))
            return 0
        if time.time() - start >= a.timeout:
            out("EXIT 6 still pending after %ds" % a.timeout)
            fix("post a needs-owner note naming the pending checks: gh pr checks %s" % a.pr)
            return 6
        time.sleep(a.interval)


# ---------- PR body ----------

PR_BODY_FIXES = {
    "contains an em dash": "replace each em dash with a comma, colon or period",
    'footer "Written by Kojo (<station>)"': "append the line: Written by Kojo (<Station>)",
    "section Decisions logged": "add a 'Decisions logged' section with the | Decision | Choice | Why | table",
    "section Guide changes": "add a 'Guide changes' section ('None: checked <paths>' if none)",
    "Decisions logged table header | Decision | Choice | Why |": "add the header row | Decision | Choice | Why | Alternatives rejected | Where logged | Source |",
    "Before/After table | Criterion | Before | After | Proof |": "add the | Criterion | Before | After | Proof | table, one row per Cn",
    "pasted proving output (a fenced block)": "paste each proving command's real output in a fenced block",
}


def cmd_pr_body(a):
    try:
        text = open(a.file, encoding="utf-8").read()
    except OSError as e:
        out("FAIL  %s" % e)
        fix("write the PR body to a file and pass its path")
        return 14
    miss = []
    if EM in text:
        miss.append("contains an em dash")
    if not re.search(r"Written by Kojo \([A-Za-z]+\)", text):
        miss.append('footer "Written by Kojo (<station>)"')
    if a.docs:
        for need in ("Decisions logged", "Guide changes"):
            if need not in text:
                miss.append("section " + need)
        if not re.search(r"\|\s*Decision\s*\|\s*Choice\s*\|\s*Why\s*\|", text):
            miss.append("Decisions logged table header | Decision | Choice | Why |")
    else:
        n = len(text.strip().splitlines())
        if n > a.max_lines:
            miss.append("%d lines, max %d" % (n, a.max_lines))
        if not re.search(r"\|\s*Criterion\s*\|\s*Before\s*\|\s*After\s*\|\s*Proof\s*\|", text):
            miss.append("Before/After table | Criterion | Before | After | Proof |")
        if "```" not in text:
            miss.append("pasted proving output (a fenced block)")
    if miss:
        out("FAIL")
        for m in miss:
            out("  - missing or wrong: " + m)
        for m in miss:
            fix(PR_BODY_FIXES.get(m.split(" (")[0].split(",")[0], "edit the PR body: " + m))
        return 14
    out("OK    PR body has every required part")
    return 0


# ---------- v2.0.0 gates ----------

def added_removed(base, paths=None):
    """Yield (path, sign, line) for added and removed lines between merge-base and the working tree."""
    mb = git("merge-base", base, "HEAD").stdout.strip()
    args = ["diff", "-U0", "--no-color", mb]
    if paths:
        args += ["--"] + list(paths)
    cur = None
    for line in git(*args).stdout.splitlines():
        if line.startswith("+++ "):
            if line.startswith("+++ b/"):
                cur = line[6:]
        elif line.startswith("--- "):
            if line.startswith("--- a/"):
                cur = line[6:]
        elif cur and line.startswith("+"):
            yield cur, "+", line[1:]
        elif cur and line.startswith("-"):
            yield cur, "-", line[1:]


TEST_FILE = re.compile(r"(\.test\.|\.spec\.|_test\.(py|go)$|(^|/)test_[^/]+\.py$|(^|/)(tests?|__tests__)/)")
RATCHET_RULES = [
    ("skip", re.compile(r"\b(it|test|describe|context)\.(skip|todo)\s*\(|\bx(it|describe|test)\s*\(|@pytest\.mark\.skip|\bt\.Skip\(|\.only\s*\(")),
    ("ts-ignore", re.compile(r"@ts-ignore|@ts-nocheck")),
    ("ts-expect-error-no-ticket", re.compile(r"@ts-expect-error(?!.*([A-Z][A-Z0-9]+-\d+|https?://))")),
    ("lint-disable", re.compile(r"eslint-disable|biome-ignore|# *noqa|# *type: *ignore|# *pylint: *disable")),
]
TREE_PATTERNS = {
    "skip": r"(it|test|describe)\.(skip|todo)\(|\.only\(",
    "ts-ignore": r"@ts-ignore|@ts-nocheck",
    "lint-disable": r"eslint-disable|biome-ignore",
}
THRESH = re.compile(r"(?i)\b([\w.-]*(threshold|coverage|budget|max[\w-]*|min[\w-]*|limit)[\w.-]*)\b\s*[:=]\s*(\d+(?:\.\d+)?)")


def tree_counts():
    counts = {}
    for key, pat in TREE_PATTERNS.items():
        r = git("grep", "-c", "-E", pat, "--", ".", ":!*.md", check=False)
        counts[key] = sum(int(l.rsplit(":", 1)[1]) for l in r.stdout.splitlines() if ":" in l)
    return counts


def cmd_ratchet(a):
    try:
        rows = list(added_removed(a.base))
        mb = git("merge-base", a.base, "HEAD").stdout.strip()
        deleted = [l.split("\t", 1)[1] for l in git("diff", "--name-status", "--diff-filter=D", mb).stdout.splitlines() if "\t" in l]
    except RuntimeError as e:
        out("WORSE unknown: %s" % e)
        fix("git fetch origin staging && kojo-check.py ratchet --base %s" % a.base)
        return 21
    bad = []
    for path, sign, line in rows:
        if sign != "+" or path.endswith(".md"):
            continue
        for key, rx in RATCHET_RULES:
            if rx.search(line):
                bad.append((key, path, line.strip()[:100]))
    for path in deleted:
        if TEST_FILE.search(path):
            bad.append(("deleted-test-file", path, ""))
    case = re.compile(r"^\s*(it|test)\s*\(|^\s*def test_")
    per_file = {}
    for path, sign, line in rows:
        if TEST_FILE.search(path) and case.search(line):
            per_file[path] = per_file.get(path, 0) + (1 if sign == "+" else -1)
    for path, net in per_file.items():
        if net < 0 and path not in deleted:
            bad.append(("deleted-test-case", path, "%d fewer test cases" % -net))
    old, new = {}, {}
    for path, sign, line in rows:
        for m in THRESH.finditer(line):
            (old if sign == "-" else new)[(path, m.group(1))] = float(m.group(3))
    for k, v_new in new.items():
        if k in old and v_new != old[k]:
            loosen_up = re.search(r"(?i)max|budget|limit", k[1]) is not None
            if (loosen_up and v_new > old[k]) or (not loosen_up and v_new < old[k]):
                bad.append(("loosened-threshold", k[0], "%s %s -> %s" % (k[1], old[k], v_new)))
    if a.baseline and os.path.exists(a.baseline):
        try:
            base_counts = json.load(open(a.baseline, encoding="utf-8")).get("counts", {})
        except (OSError, ValueError) as e:
            out("WORSE unreadable baseline: %s" % e)
            fix("git checkout %s -- %s" % (a.base, a.baseline))
            return 21
        now = tree_counts()
        for key, n in now.items():
            if key in base_counts and n > base_counts[key]:
                bad.append(("baseline-" + key, a.baseline, "%d now, baseline %d" % (n, base_counts[key])))
    if a.write_baseline:
        os.makedirs(os.path.dirname(os.path.abspath(a.write_baseline)), exist_ok=True)
        with open(a.write_baseline, "w", encoding="utf-8") as f:
            json.dump({"counts": tree_counts(), "note": "owner-approved ratchet baseline; counts may only go down"}, f, indent=2)
        out("WROTE %s" % a.write_baseline)
    if bad:
        out("WORSE %d ratchet violation(s)" % len(bad))
        for key, path, detail in bad:
            out("  - %s %s %s" % (key, path, detail))
        fixes = {
            "skip": "remove the skip or .only and fix the test; a flaky test goes through kojo-diagnose",
            "ts-ignore": "fix the type error instead of @ts-ignore",
            "ts-expect-error-no-ticket": "add a card id to the comment: // @ts-expect-error <KEY>-123 <reason>",
            "lint-disable": "fix the lint finding instead of disabling the rule",
            "deleted-test-file": "git checkout %s -- <file> (deleting tests needs a spec amendment)" % a.base,
            "deleted-test-case": "restore the removed test cases or get a spec amendment that retires them",
            "loosened-threshold": "restore the previous threshold value",
        }
        for key in sorted({b[0] for b in bad}):
            fix(fixes.get(key, "bring the count back to the baseline in %s" % a.baseline))
        return 21
    out("OK    ratchet clean (no new skips, ignores, deleted tests or loosened thresholds)")
    return 0


def glob_rx(g):
    g = g.strip().strip("`").rstrip()
    if g.endswith("/"):
        g += "**"
    rx, i = "", 0
    while i < len(g):
        c = g[i]
        if g[i:i + 3] == "**/":
            rx += "(?:.*/)?"
            i += 3
            continue
        if g[i:i + 2] == "**":
            rx += ".*"
            i += 2
            continue
        if c == "*":
            rx += "[^/]*"
        elif c == "?":
            rx += "[^/]"
        else:
            rx += re.escape(c)
        i += 1
    return re.compile("^" + rx + "$")


def spec_allowed(text):
    m = re.search(r"(?im)^(?:#+ *|\*\*)Allowed paths:?(?:\*\*)?:?(.*?)(?=^#|^\*\*[A-Z][^*\n]*:\*\*|\Z)", text, re.S)
    if not m:
        return []
    return re.findall(r"`([^`\s]+)`", m.group(1))


def cmd_scope(a):
    allowed = list(a.allowed or [])
    if a.spec:
        try:
            allowed += spec_allowed(open(a.spec, encoding="utf-8").read())
        except OSError as e:
            out("DRIFT unknown: %s" % e)
            fix("pass the frozen spec file: --spec spec.md")
            return 15
    if not allowed:
        out("DRIFT unknown: no allowed paths found. Unknown is never in scope.")
        fix("add an 'Allowed paths:' line with backticked paths to the spec, or pass --allowed '<glob>'")
        return 15
    try:
        mb = git("merge-base", a.base, "HEAD").stdout.strip()
        files = set(git("diff", "--name-only", mb).stdout.split())
        files |= set(git("ls-files", "--others", "--exclude-standard").stdout.split())
    except RuntimeError as e:
        out("DRIFT unknown: %s" % e)
        fix("git fetch origin staging && kojo-check.py scope --base %s" % a.base)
        return 15
    rxs = [glob_rx(g) for g in allowed]
    outside = sorted(f for f in files if not any(r.match(f) for r in rxs))
    out("files %d, allowed patterns %d" % (len(files), len(allowed)))
    if outside:
        out("DRIFT %d file(s) outside allowed paths" % len(outside))
        for f in outside:
            out("  - " + f)
        fix("git checkout %s -- %s   (or ask Spec for an amendment that adds the path)" % (mb[:12], " ".join(outside[:5])))
        return 15
    out("OK    every changed file is inside allowed paths")
    return 0


def cmd_flaky(a):
    cmd = [c for c in (a.command or []) if c != "--"]
    if not cmd:
        out("FAIL  no command after --")
        fix("kojo-check.py flaky --runs 20 -- <test command>")
        return 1
    fails = []
    for i in range(1, a.runs + 1):
        try:
            r = subprocess.run(cmd if len(cmd) > 1 else cmd[0], shell=len(cmd) == 1, capture_output=True, text=True, timeout=a.timeout)
            ok = r.returncode == 0
        except subprocess.TimeoutExpired:
            ok = False
        if not ok:
            fails.append(i)
    out("fail rate %d/%d" % (len(fails), a.runs))
    if fails:
        out("failing runs: %s" % ", ".join(map(str, fails)))
        fix("post the rate on the card before the fix; rerun the same N after the fix and report both")
        return 22
    out("OK    0 failures in %d runs" % a.runs)
    return 0


def ist_today(now=None):
    import datetime
    now = now or datetime.datetime.now(datetime.timezone.utc)
    return (now + datetime.timedelta(hours=5, minutes=30)).strftime("%Y-%m-%d")


def cmd_cap(a):
    day = a.date or ist_today()
    rows = []
    if os.path.exists(a.state):
        rows = [l.split() for l in open(a.state, encoding="utf-8").read().splitlines() if l.strip()]
    used = sum(1 for r in rows if len(r) >= 2 and r[0] == day and r[1] == a.station)
    out("%s %s: %d of %d proactive cards today (Asia/Calcutta)" % (day, a.station, used, a.cap))
    if used >= a.cap:
        out("CAP   daily cap reached")
        fix("append this signal to the %s digest instead of filing a card; it can be filed tomorrow" % a.station)
        return 16
    if a.record:
        os.makedirs(os.path.dirname(os.path.abspath(a.state)), exist_ok=True)
        with open(a.state, "a", encoding="utf-8") as f:
            f.write("%s %s %s\n" % (day, a.station, a.card or "-"))
        out("SAVED %s %s" % (day, a.station))
    return 0


def cmd_dryrun(a):
    rows = []
    if os.path.exists(a.state):
        for l in open(a.state, encoding="utf-8").read().splitlines():
            if l.strip():
                try:
                    rows.append(json.loads(l))
                except ValueError:
                    out("FAIL  unreadable line in %s" % a.state)
                    fix("restore %s from your backup; never hand-edit dry-run records" % a.state)
                    return 17
    if a.record:
        if not a.card or a.result not in ("PASS", "FAIL") or a.human_fixes is None:
            out("FAIL  --record needs --card, --result PASS|FAIL and --human-fixes N")
            fix("kojo-check.py dryrun --state %s --record --card <KEY>-<id> --result PASS --human-fixes 0" % a.state)
            return 17
        rec = {"card": a.card, "result": a.result, "human_fixes": a.human_fixes, "date": ist_today()}
        os.makedirs(os.path.dirname(os.path.abspath(a.state)), exist_ok=True)
        with open(a.state, "a", encoding="utf-8") as f:
            f.write(json.dumps(rec) + "\n")
        rows.append(rec)
        out("SAVED %s %s fixes=%d" % (a.card, a.result, a.human_fixes))
    streak = 0
    for r in reversed(rows):
        if r.get("result") == "PASS" and r.get("human_fixes") == 0:
            streak += 1
        else:
            break
    out("clean streak %d of %d needed (%d manual cards recorded)" % (streak, a.need, len(rows)))
    if streak >= a.need:
        out("OK    dry-run gate passed: the owner may turn on the relay and auto-triggers")
        return 0
    out("HOLD  keep the relay and auto-triggers off")
    fix("run the next manual test card end to end, then record it with --record")
    return 17


def cmd_unused(a):
    import datetime
    sdir = a.skills_dir or os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "skills")
    try:
        skills = sorted(d for d in os.listdir(sdir) if os.path.isfile(os.path.join(sdir, d, "SKILL.md")))
        lines = open(a.log, encoding="utf-8").read().splitlines()
    except OSError as e:
        out("UNKNOWN %s" % e)
        fix("export skill loads as JSONL lines {\"skill\": \"kojo-build\", \"ts\": \"2026-12-12T10:00:00Z\"} and pass --log")
        return 3
    now = datetime.datetime.fromisoformat(a.now.replace("Z", "+00:00")) if a.now else datetime.datetime.now(datetime.timezone.utc)
    cutoff = now - datetime.timedelta(days=a.days)
    seen = set()
    for l in lines:
        if not l.strip():
            continue
        try:
            d = json.loads(l)
            ts = datetime.datetime.fromisoformat(str(d["ts"]).replace("Z", "+00:00"))
        except (ValueError, KeyError, TypeError):
            continue
        if ts >= cutoff:
            seen.add(d.get("skill"))
    unused = [s for s in skills if s not in seen]
    out("skills %d, used in the last %d days %d" % (len(skills), a.days, len(skills) - len(unused)))
    if unused:
        for s in unused:
            out("  - unused: " + s)
        fix("open one kojo-lessons retirement proposal per unused skill (fold into a sibling or KOJO-RULES.md); never delete automatically")
        return 18
    out("OK    every skill was used")
    return 0


TOKEN_FILES = re.compile(r"\.(tsx|ts|jsx|js|vue|svelte|css|scss)$")
DEFAULT_TOKEN_FILE = r"(^|/)(globals|tokens?|theme|variables)\.(css|scss)$|(^|/)tailwind\.config\.[cm]?[jt]s$|(^|/)tokens?\.json$"
ARBITRARY = re.compile(r"\b[a-z][a-z0-9:/-]*-\[[^\]\s]+\]")
CORE_TOKEN_RULES = [
    ("raw-color", re.compile(r"#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch)\(\s*\d"), "use a design token (a CSS variable or scale class from the token file)"),
    ("arbitrary-value", ARBITRARY, "use the scale class from the design doc, or document the value in the design doc first"),
    ("transition-all", re.compile(r"\btransition-all\b|transition:\s*all"), "list properties: transition-colors, transition-opacity or transition-transform"),
    ("outline-without-focus", re.compile(r"\boutline-(?:none|hidden)\b|outline:\s*(?:none|0)\b"), "add a visible focus-visible ring on the same element"),
]


def design_config():
    """Reads .kojo/design.json (optional). Every repo-specific rule lives there, never in Kojo."""
    cfg = {"designDoc": "DESIGN.md", "tokenFiles": DEFAULT_TOKEN_FILE, "allowedArbitrary": [],
           "allowedColors": [], "bannedImports": [], "warn": []}
    p = os.path.join(".kojo", "design.json")
    if os.path.isfile(p):
        with open(p, encoding="utf-8") as f:
            cfg.update(json.load(f))
    doc = ""
    if os.path.isfile(cfg["designDoc"]):
        with open(cfg["designDoc"], encoding="utf-8") as f:
            doc = f.read()
    allowed = set(cfg["allowedArbitrary"]) | {m.group(0).split(":")[-1] for m in ARBITRARY.finditer(doc)}
    rules = list(CORE_TOKEN_RULES) + [(b["key"], re.compile(b["pattern"]), b["fix"]) for b in cfg["bannedImports"]]
    warns = [(b["key"], re.compile(b["pattern"]), b["fix"]) for b in cfg["warn"]]
    return cfg, allowed, {c.lower() for c in cfg["allowedColors"]}, rules, warns


def token_findings(path, line, allowed, colors, rules):
    found = []
    for key, rx, hint in rules:
        for m in rx.finditer(line):
            val = m.group(0)
            if key == "arbitrary-value" and (val.split(":")[-1] in allowed or "-[&" in val):
                continue
            if key == "raw-color":
                if val.lower() in colors:
                    continue
                if any(val in a.group(0) for a in ARBITRARY.finditer(line)):
                    continue
            if key == "outline-without-focus" and "focus-visible" in line:
                continue
            found.append((path, key, val, hint))
    return found


def cmd_tokens(a):
    try:
        rows = list(added_removed(a.base))
        mb = git("merge-base", a.base, "HEAD").stdout.strip()
        changed_files = set(git("diff", "--name-only", mb).stdout.split())
        cfg, allowed, colors, rules, warn_rules = design_config()
        token_file = re.compile(cfg["tokenFiles"])
    except (RuntimeError, ValueError, KeyError, re.error) as e:
        out("TOKENS unknown: %s" % e)
        fix("git fetch origin staging, check .kojo/design.json parses, then rerun kojo-check.py tokens --base %s" % a.base)
        return 19
    bad, warns = [], []
    for path, sign, line in rows:
        if sign != "+" or not TOKEN_FILES.search(path) or token_file.search(path) or TEST_FILE.search(path):
            continue
        bad += token_findings(path, line, allowed, colors, rules)
        for key, rx, hint in warn_rules:
            for m in rx.finditer(line):
                warns.append((path, key, m.group(0), hint))
    touched = sorted(f for f in changed_files if token_file.search(f))
    if touched and cfg["designDoc"] not in changed_files:
        bad.append((touched[0], "token-without-design-doc", "token file changed", "add the matching %s entry in the same PR (G11)" % cfg["designDoc"]))
    for path, key, val, hint in warns:
        out("warn  %s %s %s (%s)" % (path, key, val, hint))
    if bad:
        out("TOKENS %d finding(s)" % len(bad))
        for path, key, val, hint in bad:
            out("  - %s %s %s" % (path, key, val))
            fix("%s: %s" % (path, hint))
        return 19
    out("OK    no raw colors, undocumented arbitrary values or banned imports in added lines")
    return 0


def main(argv=None):
    p = argparse.ArgumentParser(prog="kojo-check", description="Deterministic Kojo gates.")
    sp = p.add_subparsers(dest="cmd", required=True)
    s = sp.add_parser("branch-name"); s.add_argument("name"); s.add_argument("--key")
    s = sp.add_parser("fresh"); s.add_argument("--base", default="staging"); s.add_argument("--remote", default="origin"); s.add_argument("--no-fetch", action="store_true")
    s = sp.add_parser("slice-size"); s.add_argument("--base", default="origin/staging"); s.add_argument("--cap", type=int, default=1000)
    s = sp.add_parser("tier0"); s.add_argument("--base", default="origin/staging")
    s = sp.add_parser("hash"); s.add_argument("kind", choices=["spec", "contract"]); s.add_argument("file")
    s = sp.add_parser("failsig")
    for f in ("--card", "--sha", "--check", "--status"):
        s.add_argument(f, required=True)
    s.add_argument("--log"); s.add_argument("--state"); s.add_argument("--record", action="store_true")
    for name in ("ready", "watch"):
        s = sp.add_parser(name)
        s.add_argument("--pr", required=True); s.add_argument("--repo"); s.add_argument("--sha")
        if name == "ready":
            s.add_argument("--base", default="staging"); s.add_argument("--stop-label", default="kojo:stop")
            s.add_argument("--critic-sha"); s.add_argument("--witness-sha"); s.add_argument("--sentinel-sha")
            s.add_argument("--flagged", action="store_true", help="card has flag:security or flag:migration")
        else:
            s.add_argument("--interval", type=float, default=10); s.add_argument("--no-checks-after", type=float, default=120)
            s.add_argument("--timeout", type=float, default=3600); s.add_argument("--include-existing-reviews", action="store_true")
    s = sp.add_parser("pr-body"); s.add_argument("file"); s.add_argument("--docs", action="store_true"); s.add_argument("--max-lines", type=int, default=40)
    s = sp.add_parser("ratchet"); s.add_argument("--base", default="origin/staging"); s.add_argument("--baseline", default=".kojo/ratchet-baseline.json"); s.add_argument("--write-baseline")
    s = sp.add_parser("scope"); s.add_argument("--spec"); s.add_argument("--allowed", action="append"); s.add_argument("--base", default="origin/staging")
    s = sp.add_parser("flaky"); s.add_argument("--runs", type=int, default=20); s.add_argument("--timeout", type=float, default=600); s.add_argument("command", nargs=argparse.REMAINDER)
    s = sp.add_parser("cap"); s.add_argument("--station", required=True); s.add_argument("--cap", type=int, default=3); s.add_argument("--state", required=True); s.add_argument("--record", action="store_true"); s.add_argument("--card"); s.add_argument("--date")
    s = sp.add_parser("dryrun"); s.add_argument("--state", required=True); s.add_argument("--record", action="store_true"); s.add_argument("--card"); s.add_argument("--result"); s.add_argument("--human-fixes", type=int); s.add_argument("--need", type=int, default=5)
    s = sp.add_parser("unused"); s.add_argument("--log", required=True); s.add_argument("--days", type=int, default=30); s.add_argument("--skills-dir"); s.add_argument("--now")
    s = sp.add_parser("tokens"); s.add_argument("--base", default="origin/staging")
    a = p.parse_args(argv)
    if a.cmd == "ready" and not a.sha:
        p.error("ready needs --sha")
    fn = {"branch-name": cmd_branch_name, "fresh": cmd_fresh, "slice-size": cmd_slice_size, "tier0": cmd_tier0,
          "hash": cmd_hash, "failsig": cmd_failsig, "ready": cmd_ready, "watch": cmd_watch, "pr-body": cmd_pr_body,
          "ratchet": cmd_ratchet, "scope": cmd_scope, "flaky": cmd_flaky, "cap": cmd_cap, "dryrun": cmd_dryrun,
          "unused": cmd_unused, "tokens": cmd_tokens}[a.cmd]
    return fn(a)


if __name__ == "__main__":
    sys.exit(main())
