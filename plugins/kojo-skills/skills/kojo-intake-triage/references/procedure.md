# Kojo Intake and Triage: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. **Keep the exact words.** Post the owner's words and their source verbatim. Scanner cards get `origin:proactive` and the evidence link.
2. **Restate in two lines:** what the owner wants, the problem behind it, the smallest change that meets it. If a wrong reading would change the route, ask one question.
3. **Dedup (G12).** Search open cards for the same symptom. On a match, append the new repro to that card and stop. Rerun the repro on the base branch preview and record whether it matched.
4. **Check it is real.** For a bug, reproduce it or attach evidence. Read prior decisions in the area first.
5. **Label from rules, not mood:**
   - Route: `route:bug`, `route:small`, `route:large`, `route:product`.
   - Tier (G7): `tier:0` only when `kojo check tier0` exits 0 on a diff. Before a diff exists, set `tier:1`, or `tier:2` for auth, money, data loss or migrations.
   - Flags: `flag:security`, `flag:migration`, `flag:perf`. Add only.
6. **Post the triage table (G10):** Type, Route, Severity, Confidence (reproduced? root cause traced to a line?), Effort, Impact, Next step.
7. **Pick the outcome:** ready (`station:spec`), needs facts (`station:inquiry`), vague or contested (run `kojo-grill`), needs the owner (`needs-owner`), or not doing it (reason in plain words; canceling needs the owner's yes).

Write the brief to last: behavior and contracts, not file paths or line numbers, which go stale while a card waits.

## v2.0.0 additions

### Orchestrator pre-picking
Every card gets one line: `Skills: kojo-spec-freeze, kojo-design-system`. Rules: 1 to 3 skills, all on the next station's menu (`station-security-matrix.md`), most specific first. Research basis: routing accuracy fell from 73.6% to 27.4% with large skill menus, while orchestrator pre-picking held about 74% (arXiv 2610.18522). The station loads exactly these; if it needs another, it says so on the card instead of browsing.

### Daily proactive cap
Before filing an `origin:proactive` card from Watch or Foreman: `$KC cap --station <watch|foreman> --cap 3 --state <file>`. Exit 16 means the station already filed 3 today (local date; pass `--utc-offset <+HH:MM>` to use the owner's zone): append the signal to the station's digest instead. After filing, rerun with `--record`.

### Dry-run gate
After each manual test card finishes (dryrun is a plugin script, not yet in the `kojo` CLI; `PYKC` as in `SKILL.md`): `$PYKC dryrun --state <file> --record --card <KEY>-<id> --result PASS|FAIL --human-fixes <n>`. `$PYKC dryrun --state <file>` exits 0 only when the last 5 records are PASS with 0 human code fixes. Until then Desk keeps the relay, queue schedules and auto-triggers off and says so in the daily digest.

### Rule of Two split
Run 1 reads the raw ask and writes a fixed-schema triage record (type, route, severity, confidence, effort, impact, next station, skills, flags, source link). Run 2 has the write tools and acts only on those fields.
