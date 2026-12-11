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
        return 1
    slug = a.name[len("kojo/%s-%s-" % (m["key"], m["id"])):]
    if len(slug) > 40:
        out("FAIL  slug is %d chars, keep it under 40" % len(slug))
        return 1
    if a.key and m["key"] != a.key:
        out("FAIL  team key %s, expected %s (from .kojo/kojo.json)" % (m["key"], a.key))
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
        return 10
    r = git("merge-base", "--is-ancestor", base, head, check=False)
    if r.returncode == 0:
        out("OK    HEAD %s contains %s/%s %s" % (head[:12], a.remote, a.base, base[:12]))
        return 0
    out("STALE HEAD %s is missing %s/%s %s. Rebase on it; every gate reruns." % (head[:12], a.remote, a.base, base[:12]))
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
        return 12
    total = counted_lines(rows)
    skipped = [p for p, _ in rows if EXCLUDED.search(p)]
    out("lines %d (cap %d; %d generated or lockfile paths excluded)" % (total, a.cap, len(skipped)))
    if total > a.cap:
        out("OVER  ask Spec to split with kojo-card-split before pushing on")
        return 12
    out("OK    under the slice cap")
    return 0


def cmd_tier0(a):
    try:
        rows = changed(a.base)
    except RuntimeError as e:
        out("tier:1  unknown (%s). Unknown is never tier:0." % e)
        return 13
    if not rows:
        out("tier:1  empty diff. Unknown is never tier:0.")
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
        return 20
    if a.record:
        if not a.state:
            out("FAIL  --record needs --state")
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


def cmd_ready(a):
    reasons = []
    try:
        pr = pr_view(a)
        repo, open_threads = unresolved_threads(a)
        behind = gh_json(["api", "repos/%s/compare/%s...%s" % (repo, a.base, a.sha)]).get("behind_by")
    except (RuntimeError, KeyError, TypeError, ValueError) as e:
        out("UNKNOWN %s. Unknown counts as not ready." % e)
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
            return 3
        head = pr.get("headRefOid")
        first = first or a.sha or head
        if pr.get("state") in ("MERGED", "CLOSED"):
            out("EXIT 7 PR is %s" % pr["state"])
            return 7
        if head != first:
            out("EXIT 4 head moved %s -> %s. Restart every gate." % (first[:12], (head or "?")[:12]))
            return 4
        if pr.get("mergeable") == "CONFLICTING":
            out("EXIT 5 merge conflict. Rebase on latest staging by intent.")
            return 5
        reviews = [r for r in pr.get("reviews") or [] if r.get("state") in ("CHANGES_REQUESTED", "COMMENTED")]
        ids = {r.get("id") or r.get("submittedAt") for r in reviews}
        if seen_reviews is None:
            seen_reviews = ids if not a.include_existing_reviews else set()
        if ids - seen_reviews:
            out("EXIT 2 new review feedback (%d). Counts toward the 3-round cap." % len(ids - seen_reviews))
            return 2
        checks = dedupe_checks(pr.get("statusCheckRollup"))
        states = {n: check_state(c) for n, c in checks.items()}
        failed = sorted(n for n, s in states.items() if s == "fail")
        if failed:
            out("EXIT 3 checks failed: %s. Counts toward the 3 [ci-fix] cap." % ", ".join(failed))
            return 3
        if not checks and time.time() - start >= a.no_checks_after:
            out("EXIT 3 no checks after %ds" % a.no_checks_after)
            return 3
        if checks and all(s == "pass" for s in states.values()):
            out("EXIT 0 all %d checks green on %s. Hand off; never merge." % (len(checks), head[:12]))
            return 0
        if time.time() - start >= a.timeout:
            out("EXIT 6 still pending after %ds" % a.timeout)
            return 6
        time.sleep(a.interval)


# ---------- PR body ----------

def cmd_pr_body(a):
    try:
        text = open(a.file, encoding="utf-8").read()
    except OSError as e:
        out("FAIL  %s" % e)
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
        return 14
    out("OK    PR body has every required part")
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
    a = p.parse_args(argv)
    if a.cmd == "ready" and not a.sha:
        p.error("ready needs --sha")
    fn = {"branch-name": cmd_branch_name, "fresh": cmd_fresh, "slice-size": cmd_slice_size, "tier0": cmd_tier0,
          "hash": cmd_hash, "failsig": cmd_failsig, "ready": cmd_ready, "watch": cmd_watch, "pr-body": cmd_pr_body}[a.cmd]
    return fn(a)


if __name__ == "__main__":
    sys.exit(main())
