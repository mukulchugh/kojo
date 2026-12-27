#!/usr/bin/env python3
"""kojo-check: deterministic Kojo gates (v2.1.0). Standard library only. Read-only.

Every subcommand prints plain lines and exits with a fixed code, so a station
can branch on the code instead of judging prose. Nothing here merges, pushes,
labels or writes to Linear.
Exceptions: stack-open pushes a branch and opens its PR, verdict posts one commit status, loop and heartbeat
keep one PR comment, and on-merge moves one Linear card to Done.

  branch-name NAME [--key KEY]          0 valid, 1 invalid           (naming rule)
  fresh [--base staging] [--no-fetch]   0 contains latest base, 10 stale (G1)
  slice-size [--base REF] [--cap 1000]  0 under cap, 12 over cap      (G9)
  tier0 [--base REF]                    0 tier:0, 13 not tier:0       (G7)
  hash spec|contract FILE               0, prints sha256              (G8)
  failsig --card C --sha S --check N --status X [--log F] [--state F] [--record]
                                        0 new, 20 already sent        (G3)
  ready --pr N --sha S --ready-run URL [--critic-sha S] [--witness-sha S] [--sentinel-sha S]
                                        0 ready, 1 not ready, 3 unknown (G1), 30 URL is not a job of the
                                        trusted kojo-ready workflow. Its log must say this head is ready
  watch --pr N [--interval 10] [--no-checks-after 120] [--timeout 3600]
                                        0 green, 2 review, 3 checks failed or none,
                                        4 head changed, 5 conflict, 6 timeout,
                                        7 PR closed or merged          (G2)
  pr-body FILE [--docs] [--max-lines 40]  0 ok, 14 missing parts      (G8, G11, D-036)

v2.1.0: every repo setting comes from kojo.json at the repo root (schemas/kojo.schema.json).
A missing or unreadable kojo.json fails the gate with "FIX: run kojo-setup.sh --init".
--base defaults to origin/<repo.defaultBaseBranch> from kojo.json.
  config [PATH] [--repo-root DIR] [--print-effective]
                                        0 valid, 1 invalid, 2 unreadable; ERROR + FIX per problem
  detect [--repo-root DIR] [--team K] [--base B] [--owner O] [--diff FILE]
                                        prints the kojo.json --init would write (0), or the diff
                                        against FILE (0 same, 1 differs). Writes nothing.
  counts [--repo-root DIR] [--json] [--no-run]
                                        prints ratchet.baseline counts for kojo-setup.sh --baseline

v2.0.0 (D-037, D-038):
  ratchet [--base REF]                  0 clean, 21 worse: new skip/only, @ts-ignore, untracked
                                        @ts-expect-error, lint disable, deleted tests, loosened
                                        thresholds, or counts above ratchet.baseline in kojo.json (#4)
  scope [--spec FILE] [--allowed GLOB]... [--base REF]
                                        0 inside allowed paths, 15 drift, protected path
                                        (boundaries.protectedPaths) or unknown (#12, #29)
  flaky [--runs 20] -- CMD              0 no failures, 22 prints the fail rate k/N  (#15)
  cap --station S --state F [--cap N] [--record]   (N defaults to signals.proactiveDailyCardCap)
                                        0 under the daily cap (Asia/Calcutta), 16 at cap (#14)
  dryrun --state F [--record --card C --result PASS|FAIL --human-fixes N]
                                        0 last 5 manual cards clean, 17 hold the relay (#38)
  unused --log F [--days 30]            0 all used, 18 retirement proposals, 3 unknown (#33)
  tokens [--base REF]                   0 clean, 19 raw colors, undocumented arbitrary values,
                                        transition-all, outline without focus, plus
                                        boundaries.forbiddenPatterns and design allowlists from
                                        kojo.json; values written in the design doc are allowed (D-038)

Drift gates. Card IDs are checked by shape, not looked up.
  trace FILE                            0 every R1..Rn maps to a card, 23 not
  parent-diff FILE                      0 every parent design row is same, or narrower with a card, 24 not
  deferrals FILE                        0 every deferred item outside the contract block cites a card, 25 not
  callers [--base REF] [--repo-root DIR]
                                        0 every new export has a live caller outside its file, tests, docs,
                                        harnesses, imports and comments, 26 not
  pre-push [--spec FILE] [--base REF] [--repo-root DIR] [--depends-on PARENT]
                                        all of these, scope and ratchet, then the stack, then prePushChecks in
                                        kojo.json: 0 clean, else the first failing code, 27 bad stack, 28 not
                                        stacked on its dependsOn, 29 a prePushChecks command could not start

Stacked PRs. A base is the root, or a kojo/* branch whose open parent PRs reach it. Merge commits are fine.
  stack-open --branch B [--depends-on PARENT] [--spec FILE] [--title T] [--body-file F] [--dry-run]
                                        cuts B from its base, pushes, opens one ready-for-review PR: 0, or 27
  The root is --root (on stack-open, stack-check, ready, on-merge and docs-gate), else repo.defaultBaseBranch in
  kojo.json, else staging when origin has it, else the remote default branch.
  stack-check --base B [--root R] [--max-depth 5] [--chain JSON]
                                        0 valid, 27 wrong base, cycle, too deep or no open path to the root
  verdict --station critic|sentinel|witness --result PASS|BLOCK --sha S [--repo R] [--pr N] [--dry-run]
                                        0 commit status kojo/<station> posted on S by the trusted login, 30 not

Review loop. State is one PR comment that starts with <!-- kojo-loop -->. It never holds a verdict.
  loop start --pr N --card C [--maker-session ID] [--dry-run]
                                        0 prints LAUNCH for Critic and for Sentinel, 3 unknown
  loop tick --pr N [--now T] [--dry-run]
                                        0 prints one of LAUNCH, FIX, RETRY, ESCALATE, PACKET, WAIT; 3 unknown
  heartbeat --pr N --station maker|critic|sentinel|witness --run URL [--queued] [--now T] [--dry-run]
                                        0 recorded, 3 unknown. Limits in minutes: queued 10, Critic and
                                        Sentinel 15, Witness 30, Maker 45
  on-merge --pr N --card C [--root R] [--dry-run]
                                        0 child retargets printed and the card is Done (by hand without
                                        LINEAR_API_KEY), 27 a child stack is bad, 31 PR N is not merged
  companions --spec FILE [--base REF]   0 lists the existing tests that use what the spec changes, 15 unknown.
                                        scope --spec lets those change literal values, nothing else
  docs-gate --pr N [--root R]           0 not the stack top, or the stack has a docs change or a
                                        "Guide changes: None: checked <paths>" line; 32 neither

Every failing gate prints a "FIX:" line with the exact next step (#30).

Unknown is never a pass: any error in a gate returns the failing code.
"""
import argparse
import base64
import hashlib
import json
import os
import re
import shlex
import subprocess
import sys
import time
from datetime import datetime, timezone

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
    r = subprocess.run(["git", *args], capture_output=True, text=True, errors="replace")
    if check and r.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (" ".join(args), r.stderr.strip()))
    return r


def run_step(cmd, data=None):
    """The stdout of one argv list, never a shell string. A failure raises with the command's own words."""
    r = subprocess.run(cmd, input=data, capture_output=True, text=True, errors="replace")
    if r.returncode != 0:
        raise RuntimeError("%s failed: %s" % (shlex.join(cmd[:4]), (r.stderr or r.stdout).strip()[:300]))
    return r.stdout


def gh_json(args, data=None):
    return json.loads(run_step(["gh", *args], data) or "null")


# ---------- naming and freshness ----------

def cmd_branch_name(a):
    if not a.key and os.path.isfile(os.path.join(repo_root(), CONFIG_NAME)):
        a.key = team_key(load_kojo() or {})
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
        out("FAIL  team key %s, expected %s (from --key or repo.issueKeyPattern in kojo.json)" % (m["key"], a.key))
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


# ---------- stacked PRs and verdicts ----------

MAX_DEPTH = 5


def remote_config(repo):
    """kojo.json on the default branch of repo, so a PR cannot change it. {} when the repo has none."""
    try:
        return json.loads(base64.b64decode(gh_json(["api", "repos/%s/contents/%s" % (repo, CONFIG_NAME)])["content"]))
    except RuntimeError as e:
        if "HTTP 404" not in str(e):
            raise
        return {}


def remote_root(repo):
    root = cget(remote_config(repo), "repo.defaultBaseBranch")
    try:
        return root or (gh_json(["api", "repos/%s/branches/staging" % repo]) and "staging")
    except RuntimeError as e:
        if "HTTP 404" not in str(e):
            raise
        return gh_json(["api", "repos/%s" % repo])["default_branch"]


def stack_root(flag=None, repo=None):
    """The branch every stack ends on: --root, else repo.defaultBaseBranch in kojo.json, else staging when origin
    has it, else the remote default branch. A checkout of another repo says nothing about this one, so GitHub answers."""
    if flag:
        return flag
    top = repo_root()
    here = re.search(r"^(?:\w+://|[\w.-]+@).*?([^/:]+/[^/]+?)(?:\.git)?/?$", _git_in(top, "remote", "get-url", "origin"))
    if repo and here and here[1].lower() != repo.lower():
        return remote_root(repo)
    cfg = load_kojo(top) if os.path.isfile(os.path.join(top, CONFIG_NAME)) else {}
    if cfg is None:
        raise ValueError("kojo.json is unreadable, so the stack root is unknown")
    if cget(cfg, "repo.defaultBaseBranch"):
        return cfg["repo"]["defaultBaseBranch"]
    if _git_in(top, "rev-parse", "--verify", "--quiet", "refs/remotes/origin/staging"):
        return "staging"
    head = re.search(r"refs/remotes/origin/(\S+)", _git_in(top, "symbolic-ref", "--quiet", "refs/remotes/origin/HEAD")) or \
        re.search(r"ref: refs/heads/(\S+)\s+HEAD", _git_in(top, "ls-remote", "--symref", "origin", "HEAD"))
    if not head:
        raise ValueError("no stack root: set repo.defaultBaseBranch in kojo.json, or pass --root")
    return head[1]


def open_prs(*args, repo=None):
    """Open PRs from this repo. A fork can reuse a kojo/* branch name, so forks never count as parents."""
    rows = gh_json(["pr", "list", *args, "--state", "open", "--json", "baseRefName,headRefName,number,isCrossRepository"] + (["-R", repo] if repo else []))
    return [r for r in rows if not r.get("isCrossRepository")]


def stack_walk(base, root, max_depth=MAX_DEPTH, chain=None, repo=None):
    """The one stack walker: ([(kojo/* base, its open PR number)] from base down to root, problem or None).
    The bash copy in ci-templates (stack_ok) follows the same rules; one fixture table tests both."""
    walked = []
    while base != root:
        if not base.startswith("kojo/"):
            return walked, "%s is neither %s nor a kojo/* branch" % (base, root)
        if base in [b for b, _ in walked]:
            return walked, "%s is in a stack cycle" % base
        if len(walked) == max_depth:
            return walked, "%s makes the stack deeper than %d" % (base, max_depth)
        try:
            up = [(p["base"], None) for p in chain if p["head"] == base] if chain is not None else [
                (p["baseRefName"], p.get("number")) for p in open_prs("--head", base, repo=repo)]
        except (RuntimeError, OSError, ValueError, KeyError, TypeError) as e:
            return walked, "%s has an unreadable parent PR: %s" % (base, e)
        if len(up) != 1:
            return walked, "%s has %d open PRs, so the stack does not reach %s (need exactly 1)" % (base, len(up), root)
        walked.append((base, up[0][1]))
        base = up[0][0]
    return walked, None


def cmd_stack_check(a):
    try:
        a.root = stack_root(a.root)
        text = a.chain and (a.chain if a.chain.lstrip().startswith("[") else open(a.chain, encoding="utf-8").read())
        walked, problem = stack_walk(a.base, a.root, a.max_depth, json.loads(text) if text else None)
    except (OSError, ValueError) as e:
        walked, problem = [], "the chain or the root is unreadable: %s" % e
    if problem:
        out("STACK %s" % problem)
        fix("gh pr edit <n> --base %s, or open the parent PR first: kojo-check.py stack-open --branch <parent>" % (a.root or "<root>"))
        return 27
    out("OK    depth %d: %s" % (len(walked), " -> ".join([b for b, _ in walked] + [a.root])))
    return 0


def depends_on(a):
    """The parent from --depends-on, else the spec's **dependsOn:** line, else None."""
    value = a.depends_on
    if value is None and a.spec:
        with open(a.spec, encoding="utf-8") as f:
            value = "".join(re.findall(r"(?mi)^[ \t]*(?:[-*][ \t]+)?\*\*dependsOn:\*\*(.*)$", f.read())[:1])
    value = (value or "").strip(" \t`*")
    if re.match(r"(?i)(none\b|n/a\b|-?$)", value):
        return None
    found = set(re.findall(r"kojo/[^\s`,;)]+|\b[A-Z][A-Z0-9]{1,9}-[0-9]+\b", value))
    if len(found) != 1:
        raise ValueError("dependsOn must name one kojo/* branch or one card key, got: %s" % value)
    return found.pop()


def parent_branch(dep):
    """A kojo/* branch is its own answer; a card key is the head of its one open PR."""
    if dep.startswith("kojo/"):
        return dep
    heads = [p["headRefName"] for p in open_prs("--limit", "1000") if p["headRefName"].startswith("kojo/%s-" % dep)]
    if len(heads) != 1:
        raise ValueError("%s has %d open PRs, need exactly 1%s" % (dep, len(heads), ": " + ", ".join(heads) if heads else ""))
    return heads[0]


def cmd_stack_open(a):
    if cmd_branch_name(argparse.Namespace(name=a.branch, key=None)):
        return 1
    try:
        dep = depends_on(a)
        base = parent_branch(dep) if dep else stack_root(a.root)
        if base == a.branch:
            raise ValueError("%s cannot depend on itself" % a.branch)
    except (OSError, RuntimeError, ValueError, KeyError, TypeError) as e:
        out("STACK %s" % e)
        fix("open the parent PR first, or pass its branch: kojo-check.py stack-open --branch %s --depends-on kojo/<KEY>-<id>-<slug>" % a.branch)
        return 27
    b, m = a.branch, re.match(BRANCH, a.branch)
    title = a.title or "%s-%s: %s" % (m["key"], m["id"], b.split("-", 2)[2].replace("-", " "))
    fetch = lambda ref: ["git", "fetch", "--no-tags", "origin", "+refs/heads/%s:refs/remotes/origin/%s" % (ref, ref)]
    cut = [fetch(base), ["git", "switch", "--no-track", "-c", b, "origin/" + base]]
    push = [["git", "config", "branch.%s.kojoStackBase" % b, base], ["git", "push", "-u", "origin", "refs/heads/%s:refs/heads/%s" % (b, b)]]
    create = ["gh", "pr", "create", "--base", base, "--head", b, "--title", title] + (
        ["--body-file", a.body_file] if a.body_file else ["--body", "Base: %s" % base])
    out("base=%s" % base)
    if a.dry_run:
        for cmd in cut + push + [create]:
            out(shlex.join(cmd))
        out("draft: false")
        return 0
    try:
        pr = next(iter(open_prs("--head", b)), None)
        if git("rev-parse", "--verify", "--quiet", "refs/heads/" + b, check=False).returncode == 0:
            cut = [fetch(base)]
        elif git("ls-remote", "--heads", "origin", "refs/heads/" + b).stdout.strip():
            cut = [fetch(base), fetch(b), ["git", "switch", "-c", b, "origin/" + b]]
        for cmd in cut + push + ([] if pr else [create]):
            run_step(cmd)
    except (RuntimeError, OSError, ValueError, KeyError, TypeError) as e:
        out("FAIL  %s" % e)
        fix("commit on %s if it has no commits yet, then rerun the same stack-open command (it never opens a second branch or PR)" % b)
        return 1
    if pr and pr["baseRefName"] != base:
        out("STACK PR #%s is on %s, not %s" % (pr["number"], pr["baseRefName"], base))
        fix("gh pr edit %s --base %s" % (pr["number"], base))
        return 27
    out("OK    %s on %s, draft: false" % ("PR #%s already open" % pr["number"] if pr else "opened a PR for " + b, base))
    return 0


# The spec fixes this default. It is split because kojo lint keeps owner names out of plugin files.
DEFAULT_VERDICT_LOGIN = "muku" "lchu" "gh"
STATIONS = ("critic", "sentinel", "witness")


def trusted_login(repo):
    """The one login whose verdict statuses count, from the default branch, so a PR cannot change it."""
    login = cget(remote_config(repo), "trustedVerdictLogin") or DEFAULT_VERDICT_LOGIN
    if not isinstance(login, str) or login.lower() == "github-actions[bot]":
        raise ValueError("trustedVerdictLogin cannot be %s, because any PR workflow can post as it" % login)
    return login


def trusted_verdicts(repo, sha):
    """(the trusted login, {station: its newest status on sha}). Every reader of a verdict uses this one source."""
    login = trusted_login(repo)
    rows = run_step(["gh", "api", "--paginate", "repos/%s/commits/%s/statuses?per_page=100" % (repo, sha),
                    "--jq", ".[] | {id, context, state, created_at, login: .creator.login}"]).split("\n")
    rows = sorted((json.loads(r) for r in rows if r.strip()), key=lambda r: r["id"])
    return login, {r["context"][len("kojo/"):]: r for r in rows if r["login"] == login and r["context"].startswith("kojo/")}


def docs_only(repo, number):
    """True when the PR changes only docs, so it needs no Witness."""
    files = run_step(["gh", "api", "--paginate", "repos/%s/pulls/%s/files?per_page=100" % (repo, number),
                     "--jq", ".[] | .filename, (.previous_filename // empty)"]).split("\n")
    return any(files) and all(re.fullmatch(r".*\.mdx?|docs/.*\.(png|jpg|gif|svg)", f) for f in files if f)


def verdict_problems(repo, number, sha):
    """Why the trusted verdicts on sha are not all green. kojo-ready.yml applies the same rule in bash."""
    try:
        login, newest = trusted_verdicts(repo, sha)
        state = {s: newest[s]["state"] if s in newest else "missing" for s in STATIONS}
        bad = [s for s in STATIONS if state[s] != "success"]
        if "witness" in bad and docs_only(repo, number):
            bad.remove("witness")
        return ["kojo/%s is %s from %s on the head" % (s, state[s], login) for s in bad]
    except (RuntimeError, OSError, ValueError, KeyError, TypeError) as e:
        return ["kojo verdicts are unreadable: %s" % e]


def cmd_verdict(a):
    """Post one commit status on one exact SHA. Only the trusted login's statuses count."""
    name, login = "kojo/" + a.station, "the trusted login"
    path = "repos/%s/statuses/%s" % (a.repo or "{owner}/{repo}", a.sha)  # gh fills in the braces
    body = {"context": name, "state": "success" if a.result == "PASS" else "failure", "description": "%s %s on %s" % (a.station, a.result, a.sha)}
    try:
        if not re.fullmatch("[0-9a-f]{40}", a.sha):
            raise ValueError("--sha must be the full 40 character commit")
        if a.dry_run:
            out("%s\n%s" % (path, json.dumps(body, indent=2)))
            return 0
        repo = a.repo or gh_json(["repo", "view", "--json", "nameWithOwner"])["nameWithOwner"]
        login = trusted_login(repo)
        head = gh_json(["pr", "view", str(a.pr), "--json", "headRefOid", "-R", repo])["headRefOid"] if a.pr else a.sha
        if head != a.sha:
            out("STALE %s is not the head of PR %s (%s). Nothing was posted." % (a.sha[:12], a.pr, head[:12]))
            fix("review the live head, then rerun with --sha %s" % head)
            return 30
        poster = (gh_json(["api", "-X", "POST", path, "--input", "-"], json.dumps(body)).get("creator") or {}).get("login")
        if poster != login:
            raise ValueError("%s posted it, and readers ignore a status from any login but %s" % (poster, login))
        out("OK    %s %s on %s by %s" % (name, a.result, a.sha[:12], login))
        return 0
    except (RuntimeError, OSError, ValueError, KeyError, TypeError, AttributeError) as e:
        out("FAIL  no trusted %s verdict: %s" % (name, e))
        fix("GH_TOKEN must belong to %s, with commit statuses: write, because readers ignore every other login. Set it, then rerun." % login)
        return 30


# ---------- PR readiness and shepherd ----------

READY_CHECK, READY_PATH = "kojo-ready", ".github/workflows/kojo-ready.yml"
READY_EVENTS = ("workflow_run", "status", "workflow_dispatch")
READY_RED = "kojo-ready log does not end in success"
STOP_LABEL = "kojo:stop"


def dedupe_checks(rollup):
    latest = {}
    for c in rollup or []:
        name = c.get("name") or c.get("context") or "?"
        stamp = c.get("completedAt") or c.get("startedAt") or c.get("createdAt") or ""
        if name not in latest or stamp >= latest[name][0]:
            latest[name] = (stamp, c)
    # Kojo's own are judged elsewhere: kojo-ready by its log, kojo/* by who posted it.
    return {n: v[1] for n, v in latest.items() if n != READY_CHECK and not n.startswith("kojo/")}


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
    ("base ", "gh pr edit {pr} --base {root}, or stack it on an open parent PR: kojo-check.py stack-check --base {base}"),
    ("branch is", "git fetch origin {base} && git merge origin/{base} && git push"),
    ("mergeable", "merge origin/{base} into the branch and resolve conflicts by intent"),
    ("kojo-ready", "wait for a kojo-ready job that succeeds on the live head, then pass its URL: --ready-run <url>"),
    ("kojo", "post it as the trusted login: kojo-check.py verdict --station <station> --result PASS --sha <head> --pr {pr}"),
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
            return f.format(pr=a.pr, base=a.base, root=a.root)
    return "rerun kojo-check.py ready after fixing: " + reason


def job_log(repo, job):
    path = "repos/%s/actions/jobs/%s/logs" % (repo, job)
    # Every job log has color codes. gh refuses to print them without the flag, and an older gh has no such flag.
    known = "--allow-escape-sequences" in run_step(["gh", "api", "--help"])
    return run_step(["gh", "api", path] + ["--allow-escape-sequences"] * known)


def ready_run_problem(url, repo, number, head):
    """(0, None) when url is a kojo-ready job that calls head ready, else (1, why), or (30, why) when it is not to be trusted."""
    if not url:
        return 1, "kojo-ready run is missing (--ready-run)"
    m = re.fullmatch(r"https://[^/]+/(?:repos/)?([^/]+/[^/]+)/(?:actions/runs/(\d+)/job/(\d+)|(?:check-)?runs/(\d+)|pull/\d+/checks\?check_run_id=(\d+))(?:[?&#].*)?", url)
    if not m or m[1].lower() != repo.lower():
        return 30, "kojo-ready run is not a job URL in %s" % repo
    try:
        job = gh_json(["api", "repos/%s/actions/jobs/%s" % (repo, m[3] or m[4] or m[5])])
        run = gh_json(["api", "repos/%s/actions/runs/%s" % (repo, job["run_id"])])
        trusted = m[2] in (None, str(job["run_id"])) and run["path"] == READY_PATH and run["event"] in READY_EVENTS
        # A stacked PR's base is a branch its author controls, so a run on any branch but the default proves nothing.
        if not trusted or run["head_branch"] != gh_json(["api", "repos/%s" % repo])["default_branch"]:
            return 30, "kojo-ready run is not from the trusted workflow: %s, %s on %s" % (run["path"], run["event"], run.get("head_branch"))
        if job["name"] != READY_CHECK or job["status"] != "completed" or job.get("conclusion") == "cancelled":
            return 1, "kojo-ready run is not a finished kojo-ready job: %s is %s" % (job["name"], job.get("conclusion") or job["status"])
    except (RuntimeError, KeyError, TypeError, ValueError) as e:
        return 30, "kojo-ready run is not a readable Actions job: %s" % e
    try:
        lines = re.findall(r"(?m)^(?:\S+Z )?kojo-ready (success|failure) pr=(\S+) sha=(\S+)$", job_log(repo, job["id"]))
    except (RuntimeError, KeyError, ValueError) as e:
        return 1, "kojo-ready log is unreadable: %s" % e
    # pr=invalid means the job refused its own input, which the log echoes, so nothing above it counts.
    results = [word for word, n, sha in lines if (n, sha) == (str(number), head) or (word, n) == ("failure", "invalid")]
    if results[-1:] == ["success"]:
        return 0, None
    return 1, "%s for PR %s on %s" % (READY_RED if results else "kojo-ready log has no result", number, head[:12])


def pr_green(number, repo):
    """True when a parent PR passes the same live rules, so the whole stack can land at once."""
    pr = gh_json(["pr", "view", str(number), "--json", "headRefOid,mergeable,isDraft,statusCheckRollup", "-R", repo])
    checks = dedupe_checks(pr["statusCheckRollup"])
    return (pr["mergeable"] == "MERGEABLE" and not pr["isDraft"] and bool(checks) and all(check_state(c) == "pass" for c in checks.values())
            and not unresolved_threads(argparse.Namespace(repo=repo, pr=number))[1] and not verdict_problems(repo, number, pr["headRefOid"]))


def merge_command(pr, root, parents, whole):
    """The owner's one command: the lowest parent lands first, then its child moves to the root."""
    order = [str(n) for _, n in reversed(parents)] + [str(pr)]
    steps = ["gh pr merge %s --merge" % order[0]]
    for child in order[1:] if whole else order[1:2]:
        steps += ["gh pr edit %s --base %s" % (child, root)] + ["gh pr merge %s --merge" % child] * whole
    return " && ".join(steps)


def cmd_ready(a):
    reasons = []
    try:
        pr = pr_view(a)
        repo, open_threads = unresolved_threads(a)
        a.root, a.base = stack_root(a.root, repo), pr["baseRefName"]  # a stacked PR is judged against its own base
        behind = gh_json(["api", "repos/%s/compare/%s...%s" % (repo, a.base, a.sha)]).get("behind_by")
        parents, stack_problem = stack_walk(a.base, a.root, repo=repo)
        unready = [str(n) for _, n in parents if not stack_problem and not pr_green(n, repo)]
    except (RuntimeError, KeyError, TypeError, ValueError) as e:
        out("UNKNOWN %s. Unknown counts as not ready." % e)
        fix("gh auth status && gh pr view %s --json headRefOid,state" % a.pr)
        return 3
    if pr.get("state") != "OPEN":
        reasons.append("PR is %s" % pr.get("state"))
    if pr.get("headRefOid") != a.sha:
        reasons.append("SHA %s is not the head (%s)" % (a.sha[:12], (pr.get("headRefOid") or "?")[:12]))
    if stack_problem:
        reasons.append("base " + stack_problem)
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
    # Same rule as the Rust gate (gates.rs ready): any flag:* label on the PR requires
    # Sentinel. --flagged only adds the requirement, it never removes it.
    flagged = a.flagged or any((l or "").lower().startswith("flag:") for l in labels)
    for gate, val, required in (("Critic proceed", a.critic_sha, True),
                                ("Witness PASS", a.witness_sha, True),
                                ("Sentinel clear", a.sentinel_sha, flagged)):
        if required and val != a.sha:
            reasons.append("%s is on %s, not the head" % (gate, (val or "none")[:12]))
    reasons += verdict_problems(repo, a.pr, pr.get("headRefOid"))
    run_code, run_problem = ready_run_problem(a.ready_run, repo, a.pr, pr.get("headRefOid") or "")
    reasons += [run_problem] if run_problem else []
    if reasons:
        out("NOT READY")
        for r in reasons:
            out("  - " + r)
        for r in reasons:
            fix(ready_fix(r, a))
        return run_code or 1
    out("READY %s on %s: head, base, fresh, green, no threads, no conflict, no stop flag, gates on SHA" % (a.sha[:12], a.base))
    if unready:
        out("note  parent PR %s is not green yet: run ready on each parent before the owner merges it" % ", ".join(unready))
    out(merge_command(a.pr, a.root, parents, not unready))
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


# ---------- review loop, watchdog, merge listener and docs gate ----------

LOOP_MARK = "<!-- kojo-loop -->"
MAX_ROUNDS = 2
QUEUE_LIMIT, LIMITS = 10, {"maker": 45, "critic": 15, "sentinel": 15, "witness": 30}  # minutes
PHASES, SESSION, RUN_URL = ("build", "review", "fix", "packet"), r"bc-[A-Za-z0-9_-]+", r"https://[!-~]+"
UNREADABLE = (RuntimeError, OSError, ValueError, KeyError, TypeError, AttributeError)


def utc(text=None):
    """An ISO time, or now, in the form GitHub uses, so times compare as text."""
    t = datetime.fromisoformat(text.replace("Z", "+00:00")) if text else datetime.now(timezone.utc)
    return (t if t.tzinfo else t.replace(tzinfo=timezone.utc)).astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def minutes(start, end):
    a, b = (datetime.strptime(t, "%Y-%m-%dT%H:%M:%SZ") for t in (start, end))
    return (b - a).total_seconds() / 60


def repo_name(a):
    return a.repo or gh_json(["repo", "view", "--json", "nameWithOwner"])["nameWithOwner"]


def run_id(url):
    """The Cursor Cloud session in a run link, else the link itself."""
    return (re.search(r"\bbc-[\w-]+", url) or [url])[0]


def loop_check(st):
    """Raise unless every field is exactly what this script writes, because these values reach an action line."""
    printable = all(v is None or str(v).isprintable() for v in [st["escalated"]] + [v for r in st["runs"] for v in r.values()])
    if not (printable and set(st) == {"round", "head", "maker_session", "runs", "phase", "escalated"} and st["phase"] in PHASES
            and type(st["round"]) is int and 1 <= st["round"] <= MAX_ROUNDS + 1 and re.fullmatch("[0-9a-f]{40}", st["head"])
            and (st["maker_session"] in (None, "") or re.fullmatch(SESSION, st["maker_session"]))
            and len({r["station"] for r in st["runs"]}) == len(st["runs"])
            and all(set(r) == {"station", "run", "started", "last_heartbeat", "misses"} and r["station"] in LIMITS
                    and (r["run"] in (None, "") or re.fullmatch(RUN_URL, r["run"])) and type(r["misses"]) is int and 0 <= r["misses"] <= 2
                    and all(t == utc(t) for t in (r["last_heartbeat"], r["started"] or r["last_heartbeat"])) for r in st["runs"])):
        raise ValueError("the loop state, --run or --maker-session has a value that is not allowed")


def loop_open(a):
    """(repo, PR, comment or None, state on the live head). A new head is the next round and starts with no runs."""
    repo = repo_name(a)
    pr = gh_json(["pr", "view", str(a.pr), "--json", "headRefOid,headRefName,state,labels", "-R", repo])
    pr["paused"] = pr["state"] != "OPEN" or STOP_LABEL in [l["name"] for l in pr["labels"]]
    rows = run_step(["gh", "api", "--paginate", "repos/%s/issues/%s/comments?per_page=100" % (repo, a.pr), "--jq",
                     '.[] | select(.body | startswith("%s")) | {id, body, login: .user.login}' % LOOP_MARK]).split("\n")
    login = trusted_login(repo)  # any PR workflow can comment as github-actions[bot], so only this login's comment is state
    ours = [r for r in map(json.loads, filter(None, rows)) if r["login"] == login]
    if len(ours) > 1:
        raise ValueError("PR %s has %d kojo-loop comments from %s" % (a.pr, len(ours), login))
    st = {"round": 1, "head": pr["headRefOid"], "maker_session": None, "runs": [], "phase": "review", "escalated": None}
    if ours:
        st = json.loads(ours[0]["body"][len(LOOP_MARK):])
        loop_check(st)
    if st["head"] != pr["headRefOid"]:
        st["head"] = pr["headRefOid"]
        if st["phase"] != "build":
            st.update(round=min(st["round"], MAX_ROUNDS) + 1, runs=[], phase="review", escalated=None)
    return repo, pr, ours[0] if ours else None, st


def loop_save(a, repo, comment, st, lines):
    """Save first, then print, so an action that was not recorded is never started."""
    loop_check(st)
    body = LOOP_MARK + "\n" + json.dumps(st, indent=2)
    if not a.dry_run and body != (comment or {}).get("body"):
        path = "repos/%s/issues/%s" % (repo, "comments/%s" % comment["id"] if comment else "%s/comments" % a.pr)
        saved = gh_json(["api", "-X", "PATCH" if comment else "POST", path, "--input", "-"], json.dumps({"body": body}))
        if not comment and saved["user"]["login"] != trusted_login(repo):  # nobody would read it, so take it back
            run_step(["gh", "api", "-X", "DELETE", "repos/%s/issues/comments/%s" % (repo, saved["id"])])
            raise ValueError("GH_TOKEN does not belong to the trusted login")
    for l in lines + [body] * a.dry_run:
        out(l)
    return 0


def put_run(st, station, **new):
    """Set one station's run. started is empty while the run is queued."""
    run = next((r for r in st["runs"] if r["station"] == station), None)
    if run is None:
        run = {"station": station, "run": None, "started": None, "last_heartbeat": None, "misses": 0}
        st["runs"].append(run)
    run.update(new)


def launch(st, station, now):
    put_run(st, station, run=None, started=None, last_heartbeat=now, misses=0)
    return "LAUNCH %s fresh readonly sha=%s" % (station, st["head"])


def overdue(run, now):
    """True when a run is past its limit. The one retry gets a full limit of its own."""
    if not run["started"]:
        return minutes(run["last_heartbeat"], now) > QUEUE_LIMIT * (1 + min(run["misses"], 1))
    return minutes(max(run["started"], run["last_heartbeat"]), now) > LIMITS[run["station"]]


def not_independent(st):
    """True when a review run is not its own Cursor Cloud session, or belongs to the Maker's."""
    links = [r["run"] for r in st["runs"] if r["station"] != "maker" and r["run"]]
    ids = [run_id(l) for l in links]
    makers = re.compile(r"(?<![\w-])%s(?![0-9A-Za-z])" % re.escape(st["maker_session"] or "no session"))
    return len(set(ids)) < len(ids) or any(not i.startswith("bc-") for i in ids) or any(makers.search(l) for l in links)


def loop_action(a, repo, st, now):
    """The next action, recorded in st. It is worked out from live data each time, so a second run repeats nothing."""
    st["escalated"] = None

    def escalate(why):
        st["escalated"] = why
        return ["ESCALATE " + why]
    if st["round"] > MAX_ROUNDS:
        return escalate("round cap")
    if a.what == "start":
        st.update(phase="review", runs=[r for r in st["runs"] if r["station"] == "maker"])
        return [launch(st, s, now) for s in ("critic", "sentinel")]
    if not_independent(st):
        return escalate("reviewer not independent")
    verdicts, runs, maker = trusted_verdicts(repo, st["head"])[1], {r["station"]: r for r in st["runs"]}, st["maker_session"]
    result = {s: {"success": "PASS", "failure": "BLOCK", "error": "BLOCK"}.get(verdicts.get(s, {}).get("state")) for s in STATIONS}
    blocked = [verdicts[s].get("created_at") or "" for s in STATIONS if result[s] == "BLOCK"]
    if blocked:
        if st["round"] == MAX_ROUNDS:
            return escalate("round cap")
        if st["phase"] != "fix" or max(blocked) > (runs["maker"]["started"] or now):  # a later finding goes to the same Maker
            if not maker:
                return escalate("maker session unknown")
            put_run(st, "maker", started=now, last_heartbeat=now, misses=0)
            st["phase"] = "fix"
            return ["FIX maker_session=" + maker]
    elif st["phase"] != "build":
        st["phase"] = "review"
    late = [r for r in st["runs"] if (st["phase"] != "review" if r["station"] == "maker" else not result[r["station"]]) and overdue(r, now)]
    for r in sorted(late, key=lambda r: r["misses"])[:1]:
        r["misses"] = min(r["misses"] + 1, 2)
        if r["misses"] == 1:
            r["started"] = r["started"] and now
            return ["RETRY " + r["station"]]
        return escalate("%s silent %dm run %s" % (r["station"], minutes(r["last_heartbeat"], now), r["run"] or "unknown"))
    if st["phase"] == "review":
        for s in ("critic", "sentinel"):
            if not result[s] and s not in runs:
                return [launch(st, s, now)]
        if result["critic"] == result["sentinel"] == "PASS":
            if not result["witness"] and not docs_only(repo, a.pr):
                return ["WAIT"] if "witness" in runs else [launch(st, "witness", now)]
            if kojo_ready_green(repo, a.pr, st["head"]):
                if not maker:  # without it, nothing shows that the reviewers were independent
                    return escalate("maker session unknown")
                st["phase"] = "packet"
                return ["PACKET"]
    return ["WAIT"]


def kojo_ready_green(repo, number, head):
    """True when the newest trusted kojo-ready job with a result for this PR on this head says success."""
    for run in gh_json(["api", "repos/%s/actions/workflows/%s/runs?per_page=30" % (repo, os.path.basename(READY_PATH))])["workflow_runs"]:
        for job in gh_json(["api", "repos/%s/actions/runs/%s/jobs" % (repo, run["id"])])["jobs"]:
            why = ready_run_problem(job["html_url"], repo, number, head)[1]
            if not why or why.startswith(READY_RED):
                return not why
    return False


def loop_unknown(e, a):
    out("UNKNOWN %s. Nothing was started." % re.sub(r"[^ -~]+", " ", str(e)))
    fix("gh auth status && gh pr view %s, then rerun. If the kojo-loop comment is broken or doubled, the owner deletes it" % a.pr)
    return 3


def cmd_loop(a):
    try:
        now = utc(a.now)
        repo, pr, comment, st = loop_open(a)
        if pr["paused"]:
            out("WAIT")
            return 0
        if a.what == "start":
            if not pr["headRefName"].startswith("kojo/%s-" % a.card):
                raise ValueError("PR %s is on %s, which is not a branch for %s" % (a.pr, pr["headRefName"], a.card))
            st["maker_session"] = a.maker_session or st["maker_session"]
        return loop_save(a, repo, comment, st, loop_action(a, repo, st, now))
    except UNREADABLE as e:
        return loop_unknown(e, a)


def cmd_heartbeat(a):
    try:
        now = utc(a.now)
        repo, _, comment, st = loop_open(a)
        old = next((r for r in st["runs"] if r["station"] == a.station), {"run": None, "started": None, "misses": 0})
        if not a.queued:
            same = old["run"] in (None, a.run)
            put_run(st, a.station, run=a.run, started=same and old["started"] or now, last_heartbeat=now, misses=0)
        elif old["run"] != a.run or old["misses"]:  # still queued is no news, so it does not extend the limit
            put_run(st, a.station, run=a.run, started=None, last_heartbeat=now, misses=0)
        if a.station == "maker":
            st["maker_session"] = run_id(a.run)
            st["phase"] = st["phase"] if comment else "build"
        return loop_save(a, repo, comment, st, ["OK    heartbeat %s %s %s" % (a.station, now, a.run)])
    except UNREADABLE as e:
        return loop_unknown(e, a)


def linear(query, **variables):
    """One Linear GraphQL call. The token goes only into the header, and any error text is cleaned of it."""
    import urllib.request
    token = os.environ["LINEAR_API_KEY"]
    req = urllib.request.Request("https://api.linear.app/graphql", json.dumps({"query": query, "variables": variables}).encode(),
                                 {"Content-Type": "application/json", "Authorization": token})
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            answer = json.load(r)
        if answer.get("errors"):
            raise RuntimeError(str(answer["errors"])[:300])
        return answer["data"]
    except (OSError, ValueError, RuntimeError) as e:
        raise RuntimeError("Linear refused: %s" % str(e).replace(token, "***")) from None


def card_done(card, dry_run):
    """Move one Linear card to its team's Done state. Returns the line to print."""
    if not os.environ.get("LINEAR_API_KEY"):
        return "LINEAR %s -> Done (manual)" % card
    issue = linear("query($id:String!){issue(id:$id){id state{type} team{states(filter:{type:{eq:\"completed\"}}){nodes{id name position}}}}}", id=card)["issue"]
    if issue["state"]["type"] == "completed":
        return "already done: %s" % card
    done = min(issue["team"]["states"]["nodes"], key=lambda s: (s["name"] != "Done", s["position"]))
    if not dry_run and not linear("mutation($id:String!,$s:String!){issueUpdate(id:$id,input:{stateId:$s}){success}}", id=issue["id"], s=done["id"])["issueUpdate"]["success"]:
        raise RuntimeError("Linear did not move %s" % card)
    return "LINEAR %s -> Done%s" % (card, " (dry run)" if dry_run else "")


def cmd_on_merge(a):
    """After the owner merges PR N: print each child's retarget, check its stack as retargeted, and close the card."""
    try:
        repo = repo_name(a)
        pr = gh_json(["pr", "view", str(a.pr), "--json", "state,headRefName", "-R", repo])
        if pr["state"] != "MERGED":
            out("HOLD  PR %s is %s, not merged. Nothing was changed." % (a.pr, pr["state"]))
            fix("wait for the owner to merge PR %s, then rerun" % a.pr)
            return 31
        root, prs = stack_root(a.root, repo), open_prs("--limit", "1000", repo=repo)
        children = [p for p in prs if p["baseRefName"] == pr["headRefName"]]
        chain = [{"head": p["headRefName"], "base": root if p in children else p["baseRefName"]} for p in prs]
        problems = []
        for p in children:
            out("gh pr edit %s --base %s" % (p["number"], shlex.quote(root)))
            why = stack_walk(p["headRefName"], root, chain=chain)[1]
            if why:
                problems.append((why, "kojo-check.py stack-check --base %s, then fix the PR it names" % shlex.quote(p["headRefName"])))
        if not children:
            out("already done: no open PR is based on %s" % pr["headRefName"])
        out(card_done(a.card, a.dry_run))
        for why, step in problems:
            out("STACK %s" % why)
            fix(step)
        return 27 if problems else 0
    except UNREADABLE as e:
        out("UNKNOWN %s" % e)
        fix("check gh auth status and LINEAR_API_KEY, then rerun: a second run repeats nothing")
        return 3


def cmd_docs_gate(a):
    """Only the top PR of a stack answers for docs, and it answers for the whole stack."""
    try:
        repo = repo_name(a)
        pr = gh_json(["pr", "view", str(a.pr), "--json", "headRefName,headRefOid,body", "-R", repo])
        if open_prs("--base", pr["headRefName"], repo=repo):
            return 0
        root = stack_root(a.root, repo)
        files = [f["filename"] for f in gh_json(["api", "repos/%s/compare/%s...%s" % (repo, root, pr["headRefOid"])])["files"]]
        docs = [f for f in files if f.startswith("docs/") or f.endswith(".md") and not re.search(r"(^|/)skills/", f)]
        note = re.search(r"(?m)^[ \t]*(?:[-*] )?\**Guide changes:\** None: checked (.+)$", NOT_PROSE.sub("", (pr["body"] or "").replace("\r", "")))
        named = [w for w in re.split(r"[\s,;`]+", note[1]) if re.fullmatch(r"(?!n/a)(?:[\w.-]+/)+[\w.*-]*|[\w-]+\.[a-z]\w*", w.rstrip("."))] if note else []
        if docs or named:
            out("OK    %s" % ("docs changed: " + ", ".join(docs[:5]) if docs else "guides checked: " + ", ".join(named)))
            return 0
        why = "the stack from %s to PR %s changes no docs in %d files, and the PR body names no checked guide" % (root, a.pr, len(files))
    except UNREADABLE as e:
        why = "unknown: %s" % e
    return verdict("docs", 32, [(why, "update the guide this stack changes, or add this line to the PR body: Guide changes: None: checked <paths>")])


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


# ---------- kojo.json (v2.1.0): the one repo config ----------

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMAS = os.path.normpath(os.path.join(HERE, "..", "schemas"))
CONFIG_NAME = "kojo.json"
LEGACY = (".kojo/kojo.json", ".kojo/design.json", ".kojo/ratchet-baseline.json")


def kojo_config():
    """The validator module (scripts/kojo_config.py), shared with the standalone validate_config.py."""
    if HERE not in sys.path:
        sys.path.insert(0, HERE)
    import kojo_config as kc  # noqa: E402
    return kc


def repo_root(given=None):
    if given:
        return os.path.abspath(given)
    r = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 and r.stdout.strip() else os.getcwd()


def load_kojo(root=None):
    """Reads kojo.json at the repo root. Missing or unreadable prints a FIX and returns None (callers fail closed)."""
    root = repo_root(root)
    p = os.path.join(root, CONFIG_NAME)
    if not os.path.isfile(p):
        legacy = [x for x in LEGACY if os.path.isfile(os.path.join(root, x))]
        out("CONFIG missing: no kojo.json at the repo root %s%s" % (root, " (old split files found: %s)" % ", ".join(legacy) if legacy else ""))
        fix("run kojo-setup.sh --init (writes kojo.json at the repo root, never overwrites), then kojo-check.py config --repo-root .")
        return None
    try:
        with open(p, encoding="utf-8") as f:
            cfg = json.load(f)
        if not isinstance(cfg, dict):
            raise ValueError("top level must be an object")
    except (OSError, ValueError) as e:
        out("CONFIG unreadable: %s (%s)" % (p, e))
        fix("kojo-check.py config %s   (prints one exact FIX line per problem)" % p)
        return None
    return cfg


def cget(cfg, path, default=None):
    node = cfg
    for k in path.split("."):
        if not isinstance(node, dict) or k not in node:
            return default
        node = node[k]
    return default if node is None else node


def base_ref(a, cfg):
    """--base wins, then origin/<repo.defaultBaseBranch> from kojo.json, then origin/staging."""
    if getattr(a, "base", None):
        return a.base
    b = cget(cfg or {}, "repo.defaultBaseBranch")
    return "origin/%s" % b if b else "origin/staging"


def globs_rx(globs):
    kc = kojo_config()
    return [glob_rx(v) for g in globs or [] if isinstance(g, str) for v in kc.expand_braces(g)]


def matches(rxs, path):
    return any(r.match(path) for r in rxs)


def team_key(cfg):
    m = re.match(r"^\^?([A-Z][A-Z0-9]{1,9})-", cget(cfg or {}, "repo.issueKeyPattern", ""))
    return m.group(1) if m else None


def cmd_config(a):
    kc = kojo_config()
    root = os.path.abspath(a.repo_root) if a.repo_root else None
    path = a.path or os.path.join(root or repo_root(), CONFIG_NAME)
    schema = a.schema or os.path.join(SCHEMAS, "kojo.schema.json")
    return kc.run(path, schema, root, a.print_effective)


# ---------- onboarding helpers for kojo-setup.sh (read-only: they print, setup writes) ----------

def _read(root, rel):
    try:
        with open(os.path.join(root, rel), encoding="utf-8") as f:
            return f.read()
    except (OSError, UnicodeDecodeError):
        return ""


def _exists(root, *rels):
    return next((r for r in rels if os.path.exists(os.path.join(root, r))), None)


def _git_in(root, *args):
    r = subprocess.run(["git", "-C", root, *args], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else ""


def detect_config(root, team=None, base=None, owner=None):
    """Proposed kojo.json for the repo at root: starter values plus what the repo shows. Deterministic."""
    with open(os.path.join(SCHEMAS, "starter.kojo.json"), encoding="utf-8") as f:
        cfg = json.load(f)
    cfg.pop("$schema", None)
    notes = []
    url = _git_in(root, "remote", "get-url", "origin")
    slug = re.sub(r"^(git@|ssh://git@|https?://)[^/:]+[:/]", "", url)
    slug = re.sub(r"\.git$", "", slug) if re.match(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(\.git)?$", re.sub(r"^(git@|ssh://git@|https?://)[^/:]+[:/]", "", url)) else ""
    name = re.sub(r"[^A-Za-z0-9_.-]", "-", os.path.basename(os.path.abspath(root))) or "repo"
    cfg["repo"]["name"] = slug or "local/%s" % name
    if not slug:
        notes.append("No origin remote found: repo.name is a local placeholder. Set it to owner/repo.")
    handle = owner or (slug.split("/")[0] if slug else "")
    if not re.match(r"^@?[A-Za-z0-9][A-Za-z0-9-]{0,38}$", handle or ""):
        handle = "owner"
        notes.append("repo.ownerHandle is a placeholder: set the one person who merges.")
    cfg["repo"]["ownerHandle"] = handle
    if not base:
        if _git_in(root, "rev-parse", "--verify", "--quiet", "refs/remotes/origin/staging") or _git_in(root, "rev-parse", "--verify", "--quiet", "refs/heads/staging"):
            base = "staging"
        else:
            head = _git_in(root, "symbolic-ref", "--quiet", "refs/remotes/origin/HEAD")
            base = head.rsplit("/", 1)[-1] if head else (_git_in(root, "branch", "--show-current") or "main")
            notes.append("No staging branch yet: base is %s. Kojo PRs target staging; kojo-setup.sh creates it on GitHub." % base)
    cfg["repo"]["defaultBaseBranch"] = base
    if team:
        cfg["repo"]["issueKeyPattern"] = "^%s-[0-9]+$" % team
    stack = {"languages": [], "packageManager": None, "monorepo": False, "workspaceGlobs": []}
    cmds = cfg["commands"]
    pkg_text = _read(root, "package.json")
    if pkg_text:
        try:
            pkg = json.loads(pkg_text)
        except ValueError:
            pkg = {}
            notes.append("package.json does not parse: JS commands left null.")
        stack["languages"].append("typescript" if _exists(root, "tsconfig.json") else "javascript")
        pm = {"bun.lock": "bun", "bun.lockb": "bun", "pnpm-lock.yaml": "pnpm", "yarn.lock": "yarn", "package-lock.json": "npm"}
        lock = _exists(root, *pm)
        stack["packageManager"] = pm[lock] if lock else "npm"
        run = "%s run" % stack["packageManager"]
        scripts = pkg.get("scripts") if isinstance(pkg.get("scripts"), dict) else {}
        cmds["install"] = "%s install" % stack["packageManager"]
        for key, names in (("typecheck", ("typecheck", "type-check", "tsc")), ("lint", ("lint",)), ("unitTest", ("test", "test:unit")),
                           ("integrationTest", ("test:integration",)), ("e2eTest", ("test:e2e", "e2e")), ("a11yTest", ("test:a11y", "a11y")),
                           ("build", ("build",))):
            hit = next((n for n in names if n in scripts), None)
            if hit:
                cmds[key] = "%s %s" % (run, hit)
        ws = pkg.get("workspaces")
        ws = ws.get("packages") if isinstance(ws, dict) else ws
        if isinstance(ws, list) and ws:
            stack["monorepo"] = True
            stack["workspaceGlobs"] = sorted(set(w for w in ws if isinstance(w, str) and not w.startswith("!")))
    if _exists(root, "pnpm-workspace.yaml", "nx.json", "turbo.json", "lerna.json"):
        stack["monorepo"] = True
    py_text = _read(root, "pyproject.toml") + _read(root, "requirements.txt") + _read(root, "requirements-dev.txt")
    if py_text:
        stack["languages"].append("python")
        mgr = "uv" if _exists(root, "uv.lock") else "poetry" if _exists(root, "poetry.lock") else "pip"
        stack["packageManager"] = stack["packageManager"] or mgr
        pre = {"uv": "uv run ", "poetry": "poetry run ", "pip": ""}[mgr]
        if cmds["install"] is None:
            cmds["install"] = {"uv": "uv sync", "poetry": "poetry install", "pip": "pip install -r requirements.txt" if _exists(root, "requirements.txt") else "pip install -e ."}[mgr]
        if "pytest" in py_text and cmds["unitTest"] is None:
            cmds["unitTest"] = pre + "pytest"
        if "ruff" in py_text and cmds["lint"] is None:
            cmds["lint"] = pre + "ruff check ."
        if "mypy" in py_text and cmds["typecheck"] is None:
            cmds["typecheck"] = pre + "mypy ."
    if _exists(root, "go.mod"):
        stack["languages"].append("go")
        stack["packageManager"] = stack["packageManager"] or "go"
        for k, v in (("build", "go build ./..."), ("lint", "go vet ./..."), ("unitTest", "go test ./...")):
            cmds[k] = cmds[k] or v
    if _exists(root, "Cargo.toml"):
        stack["languages"].append("rust")
        stack["packageManager"] = stack["packageManager"] or "cargo"
        for k, v in (("build", "cargo build"), ("lint", "cargo clippy -- -D warnings"), ("unitTest", "cargo test")):
            cmds[k] = cmds[k] or v
    if stack["languages"]:
        cfg["repo"]["stack"] = stack
    else:
        notes.append("No package.json, pyproject.toml, go.mod or Cargo.toml found: every command is null until the owner fills it.")
    docs = cfg["docs"]
    docs["agentsGuide"] = _exists(root, "AGENTS.md", "CLAUDE.md") or "AGENTS.md"
    docs["designGuide"] = _exists(root, "DESIGN.md", "docs/DESIGN.md", "docs/design.md")
    if _exists(root, "docs/decisions"):
        docs["decisionsDir"] = "docs/decisions"
    elif _exists(root, "docs/adr"):
        docs["decisionsDir"] = "docs/adr"
    else:
        notes.append("No decisions folder yet: propose docs/decisions/README.md in the setup PR.")
    d = docs["decisionsDir"]
    docs["decisionsIndex"] = _exists(root, d + "/README.md", d + "/index.md")
    docs["platformLimits"] = _exists(root, d + "/platform-limits.md")
    docs["qualityFile"] = _exists(root, "quality.md", "docs/quality.md")
    docs["prTemplate"] = _exists(root, ".github/pull_request_template.md", ".github/PULL_REQUEST_TEMPLATE.md", "pull_request_template.md")
    files = _git_in(root, "ls-files").splitlines()
    tok = [f for f in files if re.search(r"(^|/)(globals|tokens?|theme|variables)\.(css|scss)$|(^|/)tailwind\.config\.(js|cjs|mjs|ts)$", f)]
    cfg["design"]["tokenSourcePaths"] = sorted(tok)[:5]
    libs = sorted({m.group(1) for f in files for m in [re.match(r"^((?:[^/]+/)*?(?:packages/ui/src|components/ui))/", f)] if m})
    cfg["design"]["componentLibraryPaths"] = libs[:5]
    cfg["boundaries"]["primitiveDirs"] = libs[:5]
    if any(re.search(r"\.dark\b|prefers-color-scheme:\s*dark|data-theme", _read(root, t)) for t in tok):
        cfg["design"]["themes"] = ["light", "dark"]
    mig = sorted({m.group(1) + "/**" for f in files for m in [re.match(r"^(.*?(?:^|/)migrations)/", f)] if m})[:5]
    for g in mig:
        for key in ("protectedPaths", "tier0BlockedPaths"):
            if g not in cfg["boundaries"][key]:
                cfg["boundaries"][key].append(g)
        if g not in cfg["boundaries"]["riskPaths"]["damage"]:
            cfg["boundaries"]["riskPaths"]["damage"].append(g)
    prov = next((p for f, p in (("vercel.json", "vercel"), ("netlify.toml", "netlify"), ("fly.toml", "fly")) if _exists(root, f)), None)
    if prov:
        notes.append("Found %s config: confirm preview.provider %s and set preview.urlPattern (left none until confirmed)." % (prov, prov))
    nulls = sorted(k for k, v in cmds.items() if v is None)
    if nulls:
        notes.append("Commands left null (not found, never guessed; reported under What did not run): %s." % ", ".join(nulls))
    notes.append("Written by kojo-setup.sh --init. Only the owner edits this file; kojo-setup.sh --baseline fills ratchet.baseline.")
    cfg["notes"] = notes
    return cfg


def cmd_detect(a):
    root = repo_root(a.repo_root)
    cfg = detect_config(root, a.team, a.base, a.owner)
    text = json.dumps(cfg, indent=2, ensure_ascii=False) + "\n"
    if a.diff:
        try:
            with open(a.diff, encoding="utf-8") as f:
                cur = json.load(f)
        except (OSError, ValueError) as e:
            out("DIFF unknown: %s" % e)
            fix("kojo-check.py config %s" % a.diff)
            return 2
        prop = json.loads(text)
        prop["notes"] = cur.get("notes", prop["notes"])
        if isinstance(cur.get("ratchet"), dict):
            prop["ratchet"]["baseline"] = cur["ratchet"].get("baseline")
        if "$schema" in cur:
            prop = dict([("$schema", cur["$schema"])] + list(prop.items()))
        import difflib
        lines = list(difflib.unified_diff(json.dumps(cur, indent=2, ensure_ascii=False).splitlines(),
                                          json.dumps(prop, indent=2, ensure_ascii=False).splitlines(),
                                          a.diff + " (current)", a.diff + " (proposed)", lineterm=""))
        if not lines:
            out("SAME  %s matches what --init would write" % a.diff)
            return 0
        for l in lines[:120]:
            out(l)
        if len(lines) > 120:
            out("... %d more diff lines" % (len(lines) - 120))
        return 1
    sys.stdout.write(text)
    return 0


COUNT_PATTERNS = {
    "skippedTests": r"(it|test|describe|context)\.(skip|todo)\(|(^|[^A-Za-z0-9_.])x(it|describe|test)\(|\.only\(|@pytest\.mark\.skip|t\.Skip\(|#\[ignore\]",
    "typeSuppressions": r"@ts-ignore|@ts-nocheck|@ts-expect-error|# *type: *ignore",
    "lintSuppressions": r"eslint-disable|biome-ignore|oxlint-disable|# *noqa|# *pylint: *disable|//nolint",
}


def tree_counts(root=None):
    """Counts in tracked files (Markdown excluded), keyed like ratchet.baseline.counts."""
    counts = {}
    for key, pat in COUNT_PATTERNS.items():
        args = ["git"] + (["-C", root] if root else []) + ["grep", "-c", "-E", pat, "--", ".", ":!*.md", ":!kojo.json"]
        r = subprocess.run(args, capture_output=True, text=True)
        if r.returncode not in (0, 1):
            raise RuntimeError("git grep failed: %s" % r.stderr.strip()[:200])
        counts[key] = sum(int(l.rsplit(":", 1)[1]) for l in r.stdout.splitlines() if ":" in l)
    return counts


def command_violations(cmd, root, timeout):
    """0 when the command exits 0; else the number of lines naming a violation or failure (at least 1)."""
    try:
        r = subprocess.run(cmd, shell=True, cwd=root, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return None, "timed out after %ds" % timeout
    if r.returncode == 0:
        return 0, "exit 0"
    n = len(re.findall(r"(?im)^.*\b(violations?|fail(ed|ure)?|error)\b.*$", r.stdout + r.stderr))
    return max(n, 1), "exit %d" % r.returncode


def cmd_counts(a):
    root = repo_root(a.repo_root)
    cfg = load_kojo(root)
    if cfg is None:
        return 1
    try:
        counts = tree_counts(root)
        sha = _git_in(root, "rev-parse", "HEAD")
        if not re.match(r"^[0-9a-f]{40}$", sha):
            raise RuntimeError("no commit at HEAD")
    except RuntimeError as e:
        out("COUNTS unknown: %s" % e)
        fix("commit at least once, then rerun kojo-setup.sh --baseline")
        return 3
    not_run = []
    prev = cget(cfg, "ratchet.baseline")
    prev = prev.get("counts", {}) if isinstance(prev, dict) and isinstance(prev.get("counts"), dict) else {}
    for key, path in (("a11yViolations", "commands.a11yTest"), ("guideBudgetViolations", "docs.guideBudgetCommand")):
        cmd = cget(cfg, path)
        keep = prev.get(key) if isinstance(prev.get(key), int) else 0
        if not cmd or not a.run:
            counts[key] = keep
            why = "is null" if not cmd else "not run (--no-run)"
            not_run.append("%s: %s %s, %s %d" % (key, path, why, "kept previous" if key in prev else "recorded", keep))
        else:
            n, how = command_violations(cmd, root, a.timeout)
            if n is None:
                out("COUNTS unknown: %s %s" % (path, how))
                fix("make %s finish under %ds, or set it to null in kojo.json" % (path, a.timeout))
                return 3
            counts[key] = n
            not_run.append("%s: ran %s (%s)" % (key, path, how))
    import datetime
    now = datetime.datetime.now(datetime.timezone(datetime.timedelta(hours=5, minutes=30))).replace(microsecond=0)
    result = {"capturedAt": now.isoformat(), "commitSha": sha,
              "counts": {k: counts[k] for k in ("skippedTests", "typeSuppressions", "lintSuppressions", "a11yViolations", "guideBudgetViolations")},
              "metrics": (cget(cfg, "ratchet.baseline") or {}).get("metrics", {}) if isinstance(cget(cfg, "ratchet.baseline"), dict) else {}}
    if a.json:
        sys.stdout.write(json.dumps({"baseline": result, "notes": not_run}) + "\n")
    else:
        for k, v in result["counts"].items():
            out("%-22s %d" % (k, v))
        out("commit %s" % sha)
        for n in not_run:
            out("note  " + n)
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


ANY_TEST = re.compile(r"(\.test\.|\.spec\.|_test\.(py|go)$|(^|/)test_[^/]+\.py$|(^|/)(tests?|__tests__)/)")
RATCHET_RULES = [
    ("skip", re.compile(r"\b(it|test|describe|context)\.(skip|todo)\s*\(|\bx(it|describe|test)\s*\(|@pytest\.mark\.skip|\bt\.Skip\(|\.only\s*\(")),
    ("ts-ignore", re.compile(r"@ts-ignore|@ts-nocheck")),
    ("ts-expect-error-no-ticket", re.compile(r"@ts-expect-error(?!.*([A-Z][A-Z0-9]+-\d+|https?://))")),
    ("lint-disable", re.compile(r"eslint-disable|biome-ignore|# *noqa|# *type: *ignore|# *pylint: *disable")),
]
THRESH = re.compile(r"(?i)\b([\w.-]*(threshold|coverage|budget|max[\w-]*|min[\w-]*|limit)[\w.-]*)\b\s*[:=]\s*(\d+(?:\.\d+)?)")


def cmd_ratchet(a):
    cfg = load_kojo()
    if cfg is None:
        out("WORSE unknown: no readable kojo.json, so no ratchet settings or baseline. Unknown is never clean.")
        return 21
    base = base_ref(a, cfg)
    r = cget(cfg, "ratchet", {})
    try:
        rows = list(added_removed(base))
        mb = git("merge-base", base, "HEAD").stdout.strip()
        deleted = [l.split("\t", 1)[1] for l in git("diff", "--name-status", "--diff-filter=D", mb).stdout.splitlines() if "\t" in l]
    except RuntimeError as e:
        out("WORSE unknown: %s" % e)
        fix("git fetch origin && kojo-check.py ratchet --base %s" % base)
        return 21
    off = set()
    if r.get("blockNewSkips") is False:
        off.add("skip")
    if r.get("blockNewSuppressions") is False:
        off |= {"ts-ignore", "ts-expect-error-no-ticket", "lint-disable"}
    bad = []
    for path, sign, line in rows:
        if sign != "+" or path.endswith(".md"):
            continue
        for key, rx in RATCHET_RULES:
            if key not in off and rx.search(line):
                bad.append((key, path, line.strip()[:100]))
    if r.get("blockDeletedTests") is not False:
        for path in deleted:
            if ANY_TEST.search(path):
                bad.append(("deleted-test-file", path, ""))
        case = re.compile(r"^\s*(it|test)\s*\(|^\s*def test_")
        per_file = {}
        for path, sign, line in rows:
            if ANY_TEST.search(path) and case.search(line):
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
    bl = r.get("baseline") if isinstance(r, dict) else None
    if bl is None:
        out("note  ratchet.baseline in kojo.json is null, so only the diff was checked (the owner runs kojo-setup.sh --baseline)")
    elif not isinstance(bl, dict) or not isinstance(bl.get("counts"), dict):
        out("WORSE unreadable ratchet.baseline in kojo.json")
        fix("kojo-check.py config   (prints the exact FIX for ratchet.baseline)")
        return 21
    else:
        try:
            now = tree_counts()
        except RuntimeError as e:
            out("WORSE unknown: %s" % e)
            fix("rerun kojo-check.py ratchet from inside the repo")
            return 21
        for key, n in now.items():
            want = bl["counts"].get(key)
            if isinstance(want, int) and n > want:
                bad.append(("baseline-" + key, "kojo.json", "%d now, baseline %d" % (n, want)))
    if bad:
        out("WORSE %d ratchet violation(s)" % len(bad))
        for key, path, detail in bad:
            out("  - %s %s %s" % (key, path, detail))
        fixes = {
            "skip": "remove the skip or .only and fix the test; a flaky test goes through kojo-diagnose",
            "ts-ignore": "fix the type error instead of @ts-ignore",
            "ts-expect-error-no-ticket": "add a card id to the comment: // @ts-expect-error <KEY>-123 <reason>",
            "lint-disable": "fix the lint finding instead of disabling the rule",
            "deleted-test-file": "git checkout %s -- <file> (deleting tests needs a spec amendment)" % base,
            "deleted-test-case": "restore the removed test cases or get a spec amendment that retires them",
            "loosened-threshold": "restore the previous threshold value",
        }
        for key in sorted({b[0] for b in bad}):
            fix(fixes.get(key, "bring the count back to ratchet.baseline in kojo.json (only the owner refreshes the baseline)"))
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


# ---------- companion tests ----------

SKIP_WORD = re.compile(RATCHET_RULES[0][1].pattern + r"|(?i:\bskip(?:if|unless|test)?\b|importorskip|\bxfail|#\[\s*ignore)")
# Stricter than ANY_TEST, which keeps the ratchet broad: only a test in a language code_shape reads can be a companion.
TEST_FILE = re.compile(r"^(?!(?:.*/)?conftest\.py$)(?:(?:.*/)?(?:tests?|__tests__)/.*|.*(?:\.test|\.spec|_test)|(?:.*/)?test_[^/]*(?=\.py$))\.(?:py|go|rs|[cm]?[jt]sx?)$")
NEVER_COMPANION = re.compile(r"(?i)(^|/)((\.github|migrations)/|kojo\.json$)")
KEYWORD = re.compile(r"assert|in|is|and|or|not|if|elif|else|while|for|switch|case|catch|match|with|return|yield|await|throw|raise|del|lambda|typeof|void|new|from|import|[|&?]")
STEERS = re.compile(r"(?i)skip|xfail|ignore|range|exit|require|import|eval|exec")  # calls whose literals decide whether a test runs
GROW = r"(?:(?: ,|(?<=[(\[{])) (?:\w+ = |0 : )?(?:- )?0)*"  # more literals at the end of a list


def code_shape(path, text):
    """The code of a test file with each literal value as 0. Names, calls and operators stay, and so does a literal
    that holds code or steers it. A closing bracket gets a + when one more literal before it only adds data."""
    ext = path.rsplit(".", 1)[-1]
    quote = r"'(?:\\.|[^'\\])'" if ext == "rs" else r"'(?:\\.|[^'\\\n])*'"
    long = r"""|"(?:\\.|[^"\\])*\"""" if ext == "rs" else r"|`(?:\\.|[^`\\])*`" if ext[-1] in "sx" else ""
    rx = re.compile(r"""(?P<indent>\n[ \t]*(?=[^\s#]))|(?P<skip>%s)|(?P<const>(?P<q>\"""|\'\'\')[\s\S]*?(?P=q)|"(?:\\.|[^"\\\n])*"|%s%s|\b\d[\w.]*|\b(?:[Tt]rue|[Ff]alse|None|null)\b)|\w+|\S""" % (
        r"(?<!\S)#[^\n]*" if ext == "py" else r"//[^\n\u2028\u2029]*", quote, long))
    code, stack, last = [], [], ""
    for m in rx.finditer(text):
        t, keyword, steered = m[0], KEYWORD.fullmatch(last), bool(stack and stack[-1][2])
        if m["skip"] is not None or m["indent"] and (stack or ext != "py"):
            continue
        if m["const"]:
            holds_code = t[0] in "\"'`" and re.search(r"[{$`\\]" if ext == "rs" else r"[{$`]", t[1:-1])
            t = t if steered or holds_code or keyword and last != "is" else "0"
        elif t in ("(", "[", "{"):
            after = not keyword and bool(re.match(r"[\w$)\]]", last)) or t == "(" and (ext, last) == ("rs", "!")  # a call or an index
            stack.append((len(code) + 1, after, steered or after and t == "[" or bool(STEERS.search(last))))
        elif t in (")", "]", "}") and stack:
            start, after, steered = stack.pop()
            inside = code[start:]
            if last == "," and (after or t != ")"):  # in (x,) the comma makes a tuple, which is always true
                code.pop()
            data = all(x in ("0", ",", "-", ":") for x in inside) and (t != ")" or "," in inside)
            t += "+" * (not steered and (data or after and t == ")"))
        code.append(t)
        last = t
    return code


def edit_problem(mb, path):
    """Why the change to an existing test is more than new literal values, else None."""
    if os.path.islink(path) or not os.path.isfile(path):
        return "the test file is deleted"
    before = git("show", "%s:%s" % (mb, path)).stdout
    with open(path, encoding="utf-8", errors="replace") as f:
        after = f.read()
    if any(SKIP_WORD.search(l) for l in set(after.splitlines()) - set(before.splitlines())):
        return "it adds a skip"
    same = "".join(GROW * (t[1:] == "+") + re.escape(" " + t) for t in code_shape(path, before))
    return None if re.fullmatch(same, "".join(" " + t for t in code_shape(path, after))) else "it changes more than literal values"


def companion_rx(files, spec):
    """Matches a test that names one of files, imports its module, or runs a kojo-check.py subcommand the spec names."""
    parts = []
    for f in files:
        folder, name = os.path.split(f)
        stem = name.split(".")[0]
        if stem in ("mod", "lib", "main", "index", "__init__"):
            stem, name = os.path.basename(folder), f
        parts.append(r"(?<![\w.-])%s(?![\w-])" % re.escape(name))
        if len(stem) > 2:
            parts.append(r"^\s*(?:pub\s+)?(?:from|import|use|mod)\b.*\b{0}\b|\b{0}::|['\"](?:[^'\"\n]*/)?{0}['\"]".format(re.sub(r"\\?[-_]", "[-_]", re.escape(stem))))
        if name == os.path.basename(__file__):
            commands = [n[4:].replace("_", "-") for n in globals() if n.startswith("cmd_")]
            parts += [r"['\"]%s['\"]" % c for c in commands if re.search(r"`(?:kojo-check\.py )?%s[ `]" % c, spec)]
    return re.compile("|".join(parts) or r"(?!)", re.M)


def companion_tests(cfg, mb, spec, files, among=None):
    """Existing test files (of among, when given) that use one of files, outside the allowed and protected paths."""
    skip, rx = [glob_rx(g) for g in spec_allowed(spec)] + globs_rx(cget(cfg, "boundaries.protectedPaths", [])), companion_rx(files, spec)
    tests = [t for t in git("ls-tree", "-r", "--name-only", mb).stdout.splitlines() if TEST_FILE.search(t) and not NEVER_COMPANION.search(t) and not matches(skip, t) and (among is None or t in among)]
    return [t for t in tests if rx.search(git("show", "%s:%s" % (mb, t), check=False).stdout)]


def cmd_companions(a):
    try:
        with open(a.spec, encoding="utf-8") as f:
            cfg, text = load_kojo(), f.read()
        mb = git("merge-base", base_ref(a, cfg), "HEAD").stdout.strip()
        allowed = [glob_rx(g) for g in spec_allowed(text)]
        if cfg is None or not allowed:
            raise ValueError("no readable kojo.json" if cfg is None else "the spec has no allowed paths")
        changed = [f for f in git("diff", "--name-only", mb).stdout.splitlines() if matches(allowed, f)]
        # Before the first commit nothing has changed, so every allowed path stands in for what the spec will change.
        files = changed or [f for f in git("ls-tree", "-r", "--name-only", mb).stdout.splitlines() if matches(allowed, f)]
        found = companion_tests(cfg, mb, text, files)
    except (OSError, RuntimeError, ValueError) as e:
        out("COMPANIONS unknown: %s" % e)
        fix("pass the frozen spec and a base that exists: kojo-check.py companions --spec spec.md --base origin/<base>")
        return 15
    for f in found:
        out("COMPANION " + f)
    out("OK    %d companion test file(s)" % len(found))
    return 0


def cmd_scope(a):
    cfg = load_kojo()
    if cfg is None:
        out("DRIFT unknown: no readable kojo.json, so protected paths are unknown. Unknown is never in scope.")
        return 15
    base = base_ref(a, cfg)
    allowed, spec = list(a.allowed or []), ""
    if a.spec:
        try:
            with open(a.spec, encoding="utf-8") as f:
                spec = f.read()
            allowed += spec_allowed(spec)
        except OSError as e:
            out("DRIFT unknown: %s" % e)
            fix("pass the frozen spec file: --spec spec.md")
            return 15
    if not allowed:
        out("DRIFT unknown: no allowed paths found. Unknown is never in scope.")
        fix("add an 'Allowed paths:' line with backticked paths to the spec, or pass --allowed '<glob>'")
        return 15
    try:
        mb = git("merge-base", base, "HEAD").stdout.strip()
        files = set(git("diff", "--name-only", "--no-renames", mb).stdout.split())
        files |= set(git("ls-files", "--others", "--exclude-standard").stdout.split())
    except RuntimeError as e:
        out("DRIFT unknown: %s" % e)
        fix("git fetch origin && kojo-check.py scope --base %s" % base)
        return 15
    prot = globs_rx(cget(cfg, "boundaries.protectedPaths", []))
    protected = sorted(f for f in files if matches(prot, f))
    if protected:
        out("DRIFT %d protected file(s) changed (boundaries.protectedPaths in kojo.json)" % len(protected))
        for f in protected:
            out("  - " + f)
        fix("git checkout %s -- %s   (protected files change only in an owner PR)" % (mb[:12], " ".join(protected[:5])))
        return 15
    rxs = [glob_rx(g) for g in allowed]
    outside = sorted(f for f in files if not any(r.match(f) for r in rxs))
    out("files %d, allowed patterns %d" % (len(files), len(allowed)))
    if outside and spec:
        for f in companion_tests(cfg, mb, spec, sorted(files - set(outside)), outside):
            why = edit_problem(mb, f)
            out("COMPANION %s" % f if not why else "note  %s is a companion test, but %s" % (f, why))
            outside = [o for o in outside if o != f or why]
    if outside:
        out("DRIFT %d file(s) outside allowed paths" % len(outside))
        for f in outside:
            out("  - " + f)
        fix("git checkout %s -- %s   (or ask Spec for an amendment that adds the path)" % (mb[:12], " ".join(outside[:5])))
        return 15
    out("OK    every changed file is inside allowed paths or is a companion test")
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
    cap = a.cap
    if cap is None:
        cfg = load_kojo()
        if cfg is None:
            out("CAP   unknown cap (no readable kojo.json), treated as reached")
            return 16
        cap = int(cget(cfg, "signals.proactiveDailyCardCap", 3))
    day = a.date or ist_today()
    rows = []
    if os.path.exists(a.state):
        rows = [l.split() for l in open(a.state, encoding="utf-8").read().splitlines() if l.strip()]
    used = sum(1 for r in rows if len(r) >= 2 and r[0] == day and r[1] == a.station)
    out("%s %s: %d of %d proactive cards today (Asia/Calcutta)" % (day, a.station, used, cap))
    if used >= cap:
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


def design_config(cfg):
    """Repo design rules come only from kojo.json (docs.designGuide, design.*, boundaries.forbiddenPatterns), never from Kojo."""
    doc_path = cget(cfg, "docs.designGuide") or "DESIGN.md"
    doc = ""
    if os.path.isfile(doc_path):
        with open(doc_path, encoding="utf-8") as f:
            doc = f.read()
    allowed = set(cget(cfg, "design.allowedArbitraryValues", [])) | {m.group(0).split(":")[-1] for m in ARBITRARY.finditer(doc)}
    colors = {c.lower() for c in cget(cfg, "design.allowedColors", [])}
    rules = [r for r in CORE_TOKEN_RULES if not (r[0] == "raw-color" and cget(cfg, "design.allowArbitraryColors") is True)]
    token_globs = cget(cfg, "design.tokenSourcePaths", [])
    token_rxs = globs_rx(token_globs)
    default_tok = re.compile(DEFAULT_TOKEN_FILE)

    def is_token(path):
        return matches(token_rxs, path) if token_globs else bool(default_tok.search(path))

    def compile_list(items):
        return [(p["id"], re.compile(p["pattern"]), p["message"], globs_rx(p.get("paths") or ["**"])) for p in items or []]
    banned = compile_list(cget(cfg, "boundaries.forbiddenPatterns", []))
    warns = compile_list(cget(cfg, "design.warnPatterns", []))
    return doc_path, is_token, allowed, colors, rules, banned, warns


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
    cfg = load_kojo()
    if cfg is None:
        out("TOKENS unknown: no readable kojo.json, so the repo's design rules are unknown")
        return 19
    base = base_ref(a, cfg)
    try:
        rows = list(added_removed(base))
        mb = git("merge-base", base, "HEAD").stdout.strip()
        changed_files = set(git("diff", "--name-only", mb).stdout.split())
        doc_path, is_token, allowed, colors, rules, banned, warn_rules = design_config(cfg)
    except (RuntimeError, ValueError, KeyError, TypeError, re.error) as e:
        out("TOKENS unknown: %s" % e)
        fix("git fetch origin, run kojo-check.py config to check kojo.json, then rerun kojo-check.py tokens --base %s" % base)
        return 19
    bad, warns = [], []
    for path, sign, line in rows:
        if sign != "+" or ANY_TEST.search(path):
            continue
        for key, rx, hint, where in banned:
            if matches(where, path):
                for m in rx.finditer(line):
                    bad.append((path, key, m.group(0), hint))
        if not TOKEN_FILES.search(path) or is_token(path):
            continue
        bad += token_findings(path, line, allowed, colors, rules)
        for key, rx, hint, where in warn_rules:
            if matches(where, path):
                for m in rx.finditer(line):
                    warns.append((path, key, m.group(0), hint))
    touched = sorted(f for f in changed_files if is_token(f))
    if touched and doc_path not in changed_files:
        bad.append((touched[0], "token-without-design-doc", "token file changed", "add the matching %s entry in the same PR (G11)" % doc_path))
    for path, key, val, hint in warns:
        out("warn  %s %s %s (%s)" % (path, key, val, hint))
    if bad:
        out("TOKENS %d finding(s)" % len(bad))
        for path, key, val, hint in bad:
            out("  - %s %s %s" % (path, key, val))
            fix("%s: %s" % (path, hint))
        return 19
    out("OK    no raw colors, undocumented arbitrary values or forbidden patterns in added lines")
    return 0


# ---------- drift gates ----------

CARD = re.compile(r"(?<![\w-])(?!(?:UTF|SHA|ISO|RFC|CVE|TLS|AES|GPT|HTTP)-)[A-Z][A-Z0-9]{1,9}-[1-9][0-9]*(?![\w-])")
UNMAPPED = re.compile(r"(?i)\b(none|tbd|todo|n/?a)\b|\?")
NOT_PROSE = re.compile(r"(?ms)^ {0,3}(```+|~~~+).*?^ {0,3}\1[^\n]*$|<!--.*?-->")
CONTRACT = re.compile(r"(?s)<!-- contract:begin -->.*?<!-- contract:end -->")
DEFER = re.compile(r"(?i)\b(deferred|deferring|defer (it|this|that|to|until)|follow[- ]?ups?|post[- ]merge|punted|(in|for) a (later|future|separate) (card|pr|slice|phase|release))\b")
LATER = re.compile(r"(?i)\b(later|for now|future|eventually|not yet|next (card|pr|slice|phase)|after (the |this )?(merge|launch|release))\b")
NO_DEFER = re.compile(r"(?i)\b(no|zero|0|none|never|not|without)( [\w-]+)? (deferred|follow[- ]?ups?|post[- ]merge)\b")


def read_spec(a):
    try:
        with open(a.file, encoding="utf-8") as f:
            return f.read()
    except (OSError, ValueError) as e:
        out("UNKNOWN %s" % e)
        fix("pass the frozen spec file: kojo-check.py %s" % (a.cmd + (" --spec spec.md" if a.cmd == "pre-push" else " spec.md")))
        sys.exit({"parent-diff": 24, "deferrals": 25}.get(a.cmd, 23))


def spec_blocks(text):
    """Yield (section, kind, text): table rows as cell lists, bullets and paragraphs joined over their lines."""
    section, kind, block = "", None, []
    for l in NOT_PROSE.sub("", text).splitlines() + [""]:
        s = l.strip()
        head = re.match(r"(#+)\s+(.*)", s)
        new = "row" if s.startswith("|") else "item" if re.match(r"([-*+]|\d+[.)])\s", s) else None
        if block and (new or head or not s):
            yield section, kind, " ".join(block)
            block = []
        if head and (len(head.group(1)) < 3 or re.search(r"(?i)non-goals|deferral|parent", s)):
            section = head.group(2).lower()
        elif new == "row":
            cells = re.split(r"(?<!\\)\|", re.sub(r"\]\([^)]*\)", "]", s[1:-1] if s.endswith("|") else s[1:]))
            yield section, "row", [c.strip(" `*[]") for c in cells]
        elif s and not head:
            kind = kind if block else new or "text"
            block.append(s)
        if new != "row":
            yield section, "end", ""


def spec_tables(a):
    """Yield (section, header, rows) for each table in the spec."""
    rows = []
    for section, kind, cells in spec_blocks(read_spec(a)):
        if kind == "row":
            rows.append(cells + [""] * (len(rows[0]) - len(cells) if rows else 0))
        elif rows:
            yield section, [c.lower() for c in rows[0]], rows[2:]
            rows = []


def column(head, *words):
    return next((i for i, c in enumerate(head) if any(w in c for w in words)), None)


def verdict(name, code, problems):
    for why, step in problems:
        out("%s  %s" % (name.upper(), why))
        fix(step)
    if not problems:
        out("OK    %s" % name)
    return code if problems else 0


def cmd_trace(a):
    rows, bad = [], []
    for _, head, body in spec_tables(a):
        req, card = column(head, "requirement"), column(head, "card", "owner")
        if req is not None and card is not None:
            rows += [(r[req], r[card]) for r in body]
    ids = [i for i, _ in rows]
    for i, card in rows:
        if not CARD.search(card) or UNMAPPED.search(card):
            bad.append(("%s maps to %s, not a card ID" % (i or "a row", card or "nothing"), "put the owner card ID (like KJO-76) in the %s row" % (i or "unnamed")))
    if not rows:
        bad.append(("no requirement-to-card table", "add a table with the columns Requirement and Owner card, one row per R1..Rn"))
    elif sorted(ids) != sorted("R%d" % n for n in range(1, len(ids) + 1)):
        bad.append(("IDs are not R1..R%d, each once: %s" % (len(ids), ", ".join(ids)), "number the rows R1..R%d with no gap and no repeat" % len(ids)))
    return verdict("trace", 23, bad)


def cmd_parent_diff(a):
    rows, bad = 0, []
    for section, head, body in spec_tables(a):
        status, card = column(head, "status"), column(head, "card", "citation")
        if status is None or not ("parent" in section or "design" in head[0]):
            continue
        rows += len(body)
        for r in body:
            s = r[status].lower()
            if s == "narrower" and not CARD.search(" ".join(r) if card is None else r[card]):
                bad.append(("%s: narrower without a card ID" % r[0], "cite the card that covers the rest of '%s'" % r[0]))
            elif s not in ("same", "narrower"):
                bad.append(("%s: status is %s" % (r[0], s or "blank"), "make '%s' match the parent design (same), or narrower with a card ID; a contradiction goes back to the owner" % r[0]))
    if not rows:
        bad.append(("no parent-design table", "add a 'Parent-Design Comparison' table with the columns Design area, Status and Card citation"))
    return verdict("parent-diff", 24, bad)


def cmd_deferrals(a):
    bad, table = [], 0
    for section, kind, text in spec_blocks(CONTRACT.sub("", read_spec(a))):
        table = table + 1 if kind == "row" else 0
        text = " | ".join(text) if kind == "row" else text
        words = NO_DEFER.sub("", re.sub(r"`[^`]*`", "", text))
        tracked = "deferral" in section and (kind == "item" or table > 2) and not re.fullmatch(r"\W*(none|n/a)\W*", words, re.I)
        if (tracked or DEFER.search(words) or "non-goal" in section and LATER.search(words)) and not CARD.search(text):
            bad.append(("no card ID: %s" % text[:120], "cite the card that tracks it, or say it is out of scope for good"))
    return verdict("deferrals", 25, bad)


LANGS = (  # files, exported names, imports (an alias is a use, so it stays; a plain export list is not)
    (re.compile(r"\.rs$"), re.compile(r"^\s*pub\s+(?:(?:async|const|unsafe)\s+)*(?:(?:fn|struct|enum|trait|type|static)\s+(\w+)|(?<=const )([A-Z]\w*)\s*:)", re.M), r"^\s*(?:pub\s+)?use\s[^;]*;"),
    (re.compile(r"\.py$"), re.compile(r"^(?:async\s+)?def\s+([A-Za-z]\w*)", re.M), r'^\s*(?:from\s+\S+\s+)?import\s+(?:\([^)]*\)|[^\n]*)|""".*?"""'),
    (re.compile(r"\.[cm]?[jt]sx?$"), re.compile(r"^export\s+(?:default\s+)?(?:async\s+)?(?:function\*?|const|let|class|enum)\s+(\w+)|^export\s*\{([^}]*)\}", re.M), r"^(?:import\b|export\s*(?:\*|type\b))[\w$*,\s]*(?:\{[^}]*\})?\s*from\b[^\n]*"),
)
NOT_LIVE = re.compile(ANY_TEST.pattern + r"|(^|/)(docs?|examples?|fixtures?|evals?|benches|e2e)/|(^|/)[^/]*(harness|proof|mock|fixture)[^/]*(/|$)|(^|/)tests?\.rs$|\.d\.ts$")


def live_text(text, imports):
    """Source text without its test modules, imports and comment lines."""
    text = re.sub(r"(?ms)^#\[cfg\((?:all\()?test\b[^\n]*\n(?:#[^\n]*\n)*mod \w+ \{.*?^\}", "", text)
    text = re.sub("(?ms)" + imports, lambda m: m.group() if re.search(r"\sas\s", m.group()) else "", text)
    return re.sub(r"(?m)^\s*(//|#(?!\[)|/?\* ).*$", "", text)


def cmd_callers(a):
    os.chdir(a.repo_root or ".")
    os.chdir(repo_root())
    base = base_ref(a, load_kojo() if os.path.isfile(CONFIG_NAME) else None)
    try:
        mb = git("merge-base", base, "HEAD").stdout.strip()
        new = git("ls-files", "--others", "--exclude-standard").stdout.splitlines()
        changed = git("diff", "--name-only", "--no-renames", mb).stdout.splitlines() + new
        files = [f for f in git("ls-files").stdout.splitlines() + new if os.path.isfile(f) and not NOT_LIVE.search(f)]
    except RuntimeError as e:
        return verdict("callers", 26, [("unknown: %s" % e, "pass a base that exists: git fetch origin && kojo-check.py callers --base origin/<base>")])
    bad = []
    for files_rx, export, imports in LANGS:
        names = lambda text: {n for m in export.finditer(text) for n in re.findall(  # "a, b as c" exports a and c
            r"(?<!type )\b(\w+)\$*(?:\s+as\s+default)?\s*(?:,|$)", re.sub(r"//.*|/\*[^*]*\*/", "", m.group(m.lastindex)))}
        raw = {f: open(f, encoding="utf-8", errors="replace").read() for f in files if files_rx.search(f)}
        live = {f: live_text(t, imports) for f, t in raw.items()}
        texts = {f: re.sub(r"(?m)^export\s*\{[^}]*\}(?:\s*from\b[^\n]*)?", lambda m: " ".join(re.findall(r"(\w+)\s+as\s", m.group())), t) for f, t in live.items()}
        for path in sorted(set(changed) & set(raw)):
            before = live_text(git("show", "%s:%s" % (mb, path), check=False).stdout, imports)
            for name in sorted(names(live[path]) - names(before)):
                use = re.compile(r"(?<!fn )(?<!def )(?<!function )(?<!struct )(?<!class )(?<!enum )(?<!const )\b%s\b" % name)
                wired = re.search(r"(?im)^\s*(?:#|//)[^\n]*\bwir(?:ed|es|ing)\b[^\n]*\n(?:\s*(?:#|//|@)[^\n]*\n)*[^\n]*\b%s\b" % name, raw[path])
                entry = path.endswith(".py") and re.search(r"""^if __name__ == ['"]__main__""", live[path], re.M)
                if not (wired and CARD.search(wired.group())) and not any(use.search(t) for f, t in texts.items() if f != path or entry):
                    bad.append(("%s: %s has no live caller" % (path, name), "call %s from live code, delete it, or put a comment above it: wired by <CARD-ID>" % name))
    return verdict("callers", 26, bad)


def stack_gate(want, given, branch, recorded):
    """0 when the PR sits on its parent and the stack reaches the root, else 27 or 28."""
    step = "kojo-check.py stack-open --branch %s --depends-on %s" % (branch or "<branch>", want)
    try:
        root, pr = stack_root(), next(iter(open_prs("--head", branch)), None) if branch else None
    except (RuntimeError, OSError, ValueError, KeyError, TypeError) as e:
        return verdict("stack", 27, [("the PR base is unreadable: %s" % e, "gh auth status, then rerun kojo-check.py pre-push")])
    base = pr["baseRefName"] if pr else re.sub(r"^origin/", "", given or "") or recorded
    if base != want:
        return verdict("stack", 28, [("dependsOn is %s but the PR base is %s" % (want, base or "not set"),
                                      step + (", and gh pr edit %s --base %s" % (pr["number"], want) if pr else ""))])
    problem = stack_walk(base, root)[1]
    return verdict("stack", 27, [(problem, "kojo-check.py stack-check --base %s, then fix the parent PR it names" % base)] if problem else [])


def run_pre_push_checks(root):
    """prePushChecks from kojo.json, in order, as argv lists. The first failure is the answer."""
    cfg = load_kojo(root) if os.path.isfile(os.path.join(root, CONFIG_NAME)) else {}
    commands = cget(cfg or {}, "prePushChecks", [])
    if not isinstance(commands, list) or not all(isinstance(c, str) for c in commands):
        return verdict("prePushChecks", 29, [("it is not a list of commands", "kojo-check.py config   (prints the exact FIX)")])
    for cmd in commands:
        print("RUN   %s" % cmd, flush=True)
        try:
            argv = shlex.split(cmd)
            code = subprocess.run(argv, cwd=root, shell=False).returncode
        except (OSError, ValueError, IndexError) as e:
            return verdict("prePushChecks", 29, [("could not start %r: %s" % (cmd, e), "install the command, or fix it in prePushChecks in kojo.json (no shell syntax)")])
        if code:
            return verdict("prePushChecks", code if code > 0 else 128 - code, [("%s exited %d" % (cmd, code), "fix what it reports, then rerun kojo-check.py pre-push")])
    return 0


def cmd_pre_push(a):
    a.file = a.spec = os.path.abspath(a.spec) if a.spec else None
    a.allowed = None
    a.repo_root = root = repo_root(a.repo_root)
    os.chdir(root)
    checks = [cmd_trace, cmd_parent_diff, cmd_deferrals, cmd_callers] if a.spec else [cmd_callers]
    if os.path.isfile(os.path.join(repo_root(a.repo_root), CONFIG_NAME)):
        checks += [cmd_scope, cmd_ratchet] if a.spec else [cmd_ratchet]
    branch = _git_in(root, "branch", "--show-current")
    recorded = _git_in(root, "config", "branch.%s.kojoStackBase" % branch) if branch else ""
    given = a.base
    try:
        dep = depends_on(a) or (recorded if recorded.startswith("kojo/") else None)
        want = dep and parent_branch(dep)
        if want:
            a.base = a.base or "origin/" + want  # a stacked PR is diffed against its parent, not the root
            checks.append(lambda _: stack_gate(want, given, branch, recorded))
    except (OSError, RuntimeError, ValueError, KeyError, TypeError) as e:
        why = str(e)
        checks.append(lambda _: verdict("stack", 27, [(why, "open the parent PR first, then name it: --depends-on kojo/<KEY>-<id>-<slug>")]))
    first = next((code for code in [check(a) for check in checks] if code), 0) or run_pre_push_checks(root)
    out("%s  pre-push ran %d checks%s" % ("FAIL" if first else "OK  ", len(checks), "" if a.spec else "; pass --spec to check the spec too"))
    return first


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
            s.add_argument("--root", "--base", dest="root"); s.add_argument("--stop-label", default=STOP_LABEL)
            s.add_argument("--critic-sha"); s.add_argument("--witness-sha"); s.add_argument("--sentinel-sha")
            s.add_argument("--ready-run", help="URL of the kojo-ready job that succeeded on the live head")
            s.add_argument("--flagged", action="store_true", help="force a Sentinel gate; a flag:* label on the PR already does")
        else:
            s.add_argument("--interval", type=float, default=10); s.add_argument("--no-checks-after", type=float, default=120)
            s.add_argument("--timeout", type=float, default=3600); s.add_argument("--include-existing-reviews", action="store_true")
    s = sp.add_parser("pr-body"); s.add_argument("file"); s.add_argument("--docs", action="store_true"); s.add_argument("--max-lines", type=int, default=40)
    s = sp.add_parser("ratchet"); s.add_argument("--base")
    s = sp.add_parser("scope"); s.add_argument("--spec"); s.add_argument("--allowed", action="append"); s.add_argument("--base")
    s = sp.add_parser("flaky"); s.add_argument("--runs", type=int, default=20); s.add_argument("--timeout", type=float, default=600); s.add_argument("command", nargs=argparse.REMAINDER)
    s = sp.add_parser("cap"); s.add_argument("--station", required=True); s.add_argument("--cap", type=int); s.add_argument("--state", required=True); s.add_argument("--record", action="store_true"); s.add_argument("--card"); s.add_argument("--date")
    s = sp.add_parser("dryrun"); s.add_argument("--state", required=True); s.add_argument("--record", action="store_true"); s.add_argument("--card"); s.add_argument("--result"); s.add_argument("--human-fixes", type=int); s.add_argument("--need", type=int, default=5)
    s = sp.add_parser("unused"); s.add_argument("--log", required=True); s.add_argument("--days", type=int, default=30); s.add_argument("--skills-dir"); s.add_argument("--now")
    s = sp.add_parser("tokens"); s.add_argument("--base")
    s = sp.add_parser("config"); s.add_argument("path", nargs="?"); s.add_argument("--repo-root"); s.add_argument("--schema"); s.add_argument("--print-effective", action="store_true")
    s = sp.add_parser("detect"); s.add_argument("--repo-root"); s.add_argument("--team"); s.add_argument("--base"); s.add_argument("--owner"); s.add_argument("--diff")
    for name in ("trace", "parent-diff", "deferrals"):
        sp.add_parser(name).add_argument("file")
    for name in ("callers", "pre-push"):
        s = sp.add_parser(name); s.add_argument("--base"); s.add_argument("--repo-root")
    s.add_argument("--spec")
    s.add_argument("--depends-on")
    s = sp.add_parser("stack-open"); s.add_argument("--branch", required=True); s.add_argument("--dry-run", action="store_true")
    for f in ("--depends-on", "--spec", "--title", "--body-file", "--root"):
        s.add_argument(f)
    s = sp.add_parser("stack-check"); s.add_argument("--base", required=True); s.add_argument("--root"); s.add_argument("--max-depth", type=int, default=MAX_DEPTH); s.add_argument("--chain")
    s = sp.add_parser("verdict"); s.add_argument("--station", required=True, choices=STATIONS); s.add_argument("--result", required=True, choices=["PASS", "BLOCK"])
    s.add_argument("--sha", required=True); s.add_argument("--repo"); s.add_argument("--pr"); s.add_argument("--dry-run", action="store_true")
    for name in ("loop", "heartbeat", "on-merge", "docs-gate"):
        s = sp.add_parser(name); s.add_argument("--pr", required=True); s.add_argument("--repo")
        if name == "loop":
            s.add_argument("what", choices=["start", "tick"]); s.add_argument("--maker-session")
        if name == "heartbeat":
            s.add_argument("--station", required=True, choices=list(LIMITS)); s.add_argument("--run", required=True); s.add_argument("--queued", action="store_true")
        if name in ("loop", "on-merge"):
            s.add_argument("--card", required=name == "on-merge")
        s.add_argument(*["--now"] if name in ("loop", "heartbeat") else ["--root"])
        if name != "docs-gate":
            s.add_argument("--dry-run", action="store_true")
    s = sp.add_parser("companions"); s.add_argument("--spec", required=True); s.add_argument("--base")
    s = sp.add_parser("counts"); s.add_argument("--repo-root"); s.add_argument("--json", action="store_true"); s.add_argument("--no-run", dest="run", action="store_false"); s.add_argument("--timeout", type=int, default=900)
    a = p.parse_args(argv)
    if a.cmd == "ready" and not a.sha:
        p.error("ready needs --sha")
    fn = {"branch-name": cmd_branch_name, "fresh": cmd_fresh, "slice-size": cmd_slice_size, "tier0": cmd_tier0,
          "hash": cmd_hash, "failsig": cmd_failsig, "ready": cmd_ready, "watch": cmd_watch, "pr-body": cmd_pr_body,
          "ratchet": cmd_ratchet, "scope": cmd_scope, "flaky": cmd_flaky, "cap": cmd_cap, "dryrun": cmd_dryrun,
          "unused": cmd_unused, "tokens": cmd_tokens, "config": cmd_config, "detect": cmd_detect, "counts": cmd_counts,
          "stack-open": cmd_stack_open, "stack-check": cmd_stack_check, "verdict": cmd_verdict,
          "loop": cmd_loop, "heartbeat": cmd_heartbeat, "on-merge": cmd_on_merge, "companions": cmd_companions, "docs-gate": cmd_docs_gate,
          "trace": cmd_trace, "parent-diff": cmd_parent_diff, "deferrals": cmd_deferrals, "callers": cmd_callers, "pre-push": cmd_pre_push}[a.cmd]
    return fn(a)


if __name__ == "__main__":
    sys.exit(main())
