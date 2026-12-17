# Setup checklist

Follow these steps in order to stand up a new Kojo instance for your team.

---

## Step 1: Prepare your config repo

- [ ] Clone or fork `kojo` into a private repository.
- [ ] Copy `examples/sample-app/` to `examples/<your-org>/` and update:
  - Target application repository (`<org>/<app-repo>`)
  - Target base branch (`staging`) and production branch (`main`)
  - Linear workspace and team key (`<LINEAR_TEAM>`). The key lives only in `repo.issueKeyPattern` (`kojo init --team KEY` writes it); see [`examples/team-kjo/`](examples/team-kjo/README.md)
  - Human Owner name and escalation rules
  - Any protected paths or modules
- [ ] Verify GitHub Actions is enabled so `.github/workflows/validate.yml` runs on every push and PR (a copy of `ci-templates/validate.yml`; a fork with its own CI can copy the template instead).
- [ ] Protect `main` in your config repo: require pull requests and disallow direct pushes.
- [ ] In every fresh clone of the app repo, run `kojo init` before `kojo try` (hook files are per machine and gitignored), then `kojo doctor`.

---

## Step 2: Configure Linear

- [ ] Choose or create the dedicated Linear team for factory cards (for example, `KEY`).
- [ ] Keep standard workflow states: `Triage`, `Backlog`, `Todo`, `In Progress`, `Done`, `Canceled`, `Duplicate`.
- [ ] Create the `factory` label group and all labels listed in [`linear-labels.md`](linear-labels.md):
  - Routes: `route:bug`, `route:small`, `route:large`, `route:product`
  - Tiers: `tier:0`, `tier:1`, `tier:2`
  - Flags: `flag:security`, `flag:migration`, `flag:perf`
  - Stations: `station:spec`, `station:maker`, `station:critic`, `station:witness`, `station:recorder`
  - Origin: `origin:proactive`

---

## Step 3: Configure GitHub branch protections (target app repo)

- [ ] Ensure `staging` and `main` branches exist.
- [ ] Protect `main` and `staging`:
  - Disallow force-push and branch deletion.
  - Require pull requests before merging.
  - Restrict merge rights to the Owner (no bot auto-merge).
- [ ] Grant Maker branch-only write access (open PRs targeting `staging` only; no push to `staging` or `main`).
- [ ] Grant Critic, Sentinel, Witness, and Recorder read-only GitHub access.

---

## Step 4: Create the station bots

Create 6 standing bots (plus 4 on-demand subagents/scripts). For each bot:
1. Paste [`shared-template.md`](shared-template.md) at the top of its system prompt (substituting `<OWNER>` and `<LINEAR_TEAM>`).
2. Paste the corresponding card from [`stations/`](stations/) below it.
3. Enforce model vendor separation (see [`conventions.md`](conventions.md)): Critic, Sentinel, and Recorder must not share Maker's model vendor.

| Bot | Card | Access level |
|---|---|---|
| **Desk** | [`stations/desk.md`](stations/desk.md) | Chat/voice interface; Linear issue creation (with Owner approval); read-only Slack, email, calendar, meeting notes |
| **Spec** | [`stations/spec.md`](stations/spec.md) | Read-only Linear, docs, meeting notes; invokes Inquiry subagent |
| **Maker** | [`stations/maker.md`](stations/maker.md) | Cloud agent VM; branch-only GitHub PR access; isolated preview DB only (no staging/prod DB creds) |
| **Critic** | [`stations/critic.md`](stations/critic.md) | Read-only GitHub; invokes Sentinel subagent on `flag:security` or `flag:migration` |
| **Witness** | [`stations/witness.md`](stations/witness.md) | Headless Playwright / browser against PR preview URL; dedicated scoped test identity from vault |
| **Recorder** | [`stations/recorder.md`](stations/recorder.md) | Read-only git, CI, Linear, hosting, analytics, tracing, error tracking; fresh isolated run per card |

On-demand subagents (no standing bot required initially):
- [ ] **Sentinel** ([`stations/sentinel.md`](stations/sentinel.md)): invoked by Critic on `flag:security` or `flag:migration`.
- [ ] **Inquiry** ([`stations/inquiry.md`](stations/inquiry.md)): invoked by Spec and Maker for cited research briefs.
- [ ] **Watch** ([`stations/watch.md`](stations/watch.md)): post-release and scanner monitor; files `origin:proactive` Triage cards.
- [ ] **Foreman** ([`stations/foreman.md`](stations/foreman.md)): starts weekly after 20 cards of traces; opens PRs against this config repo.

---

## Step 5: Connect read-only MCP / API connectors

Connect only the minimum permissions each station needs:
- [ ] **Linear**: Desk (create/update with Owner approval); other stations read card and swap `station:*` label.
- [ ] **GitHub**: Maker (branch-only PRs to `staging`); Critic, Sentinel, Recorder (read-only); Foreman (branch-only PRs to config repo).
- [ ] **Observability (read-only)**: Error tracking (Sentry), analytics (PostHog), AI traces (Langfuse), hosting (Vercel), background jobs (Trigger.dev / Inngest).
- [ ] **Comms (strictly read-only)**: Slack, email, calendar, meeting notes (Granola), docs (Notion). Never grant write/send scopes to factory bots.
- [ ] **Test identity**: Create a dedicated, scoped test account in your secret vault for Witness to run signed-in preview checks.

---

## Step 6: Wire Upstash QStash and Conveyor (optional at day 1)

You can run the first 20 cards manually with each station swapping its own `station:*` label. When ready to automate routing:
- [ ] Create a **separate, factory-only** Upstash account (see [`upstash-plan.md`](upstash-plan.md)).
- [ ] Add QStash token and signing keys via masked secret fields (never in files).
- [ ] Deploy the Conveyor HTTP router and register the QStash topics and inbound webhooks (Linear, GitHub, cloud agent status).
- [ ] Enable scheduled routines (daily digest, factory tick, weekly Foreman retro) only after explicit Owner approval.
