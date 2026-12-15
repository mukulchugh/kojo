# ![Kojo • Software factory](assets/kojo-header.svg)

**Kojo turns a bug report or feature idea into a reviewed pull request.** Separate AI agents write the code, review the diff and test the preview. You see the evidence for each requirement, what went untested and where the risks are. You decide whether to merge.

[Try Kojo](#try-kojo) · [Example](#follow-a-fix) · [Team setup](#set-up-a-team) · [Skills](plugins/kojo-skills/README.md)

## Follow a fix

> “The breadcrumb trail flashes a spinner every time I go back to a page I’ve already opened.”

Hiding the spinner everywhere would leave a blank space on first visit. In Kojo’s [example spec](plugins/kojo-skills/skills/kojo-spec-freeze/references/worked-example.md), the fix has to pass three checks.

| What to try | Expected result |
| --- | --- |
| Go back to a page you’ve visited | The saved label appears immediately. |
| Open a page for the first time | The loading indicator stays until the label arrives. |
| Switch between two pages | Each page keeps its own label. |

**Spec** records those checks before **Maker** writes code. **Critic** reviews the diff. **Witness** [tests each case](plugins/kojo-skills/skills/kojo-witness-proof/references/worked-example.md) on the preview without reading the diff.

The owner gets a [one-page merge packet](plugins/kojo-skills/skills/kojo-merge-packet/references/worked-example.md) with the change, evidence, risks, rollback plan and gaps in coverage. In this example, the packet calls out a mobile browser that nobody tested.

## Try Kojo

### Rehearse a card locally

Build the [CLI](crates/) with `cargo build --release` from the root of this repository. Follow the [onboarding guide](ARCHITECTURE.md#4-onboarding-flow) to configure your project. Run `kojo try` there to test a sample change in a temporary clone. It reports which checks passed without pushing or merging.

### Install the plugin

The [Kojo plugin](plugins/kojo-skills/README.md) bundles the skills, commands and automated checks. The [factory blueprint](SETUP.md) shows how to add shared work cards, specialist roles and handoffs.

If your client supports the `/plugin marketplace` command, run each line separately.

```text
/plugin marketplace add mukulchugh/kojo
/plugin install kojo-skills@kojo
```

For other clients, see the [installation options](plugins/kojo-skills/README.md#install).

In a configured project, run [`/kojo-intake`](plugins/kojo-skills/commands/kojo-intake.md) with a bug report and a link to its source. You’ll get a draft work card with a risk level, flags and a suggested next step. You decide whether to file it.

<details>
<summary><strong>Verify a local clone without installing the plugin</strong></summary>

From the root of a clone, verify the skill hashes and validate the sample configuration.

```sh
uv run --no-project plugins/kojo-skills/scripts/kojo-install.py --verify
uv run --no-project plugins/kojo-skills/scripts/kojo-check.py config plugins/kojo-skills/schemas/starter.kojo.json
```

Expect a [lockfile](plugins/kojo-skills/skills.lock.json) match and an `OK` result for the [starter file](plugins/kojo-skills/schemas/starter.kojo.json). Neither command sets up your repository.

</details>

## Set up a team

1. **Configure the target repository.** Review [what setup changes](plugins/kojo-skills/schemas/ONBOARDING-STANDARD.md) before running `/kojo-init`. It previews and then applies changes, which can include branches and labels. The root `kojo.json` records test commands, protected paths and preview settings.
2. **Assign the stations.** Each station is an agent role. Follow the [setup checklist](SETUP.md) to configure branch protections, connect your tracker and pair the [shared prompt](shared-template.md) with each [station card](stations/). Keep the writer and its reviewers on different model vendors.
3. **Start with manual handoffs.** Desk records the request and assigns the first station. Every station reads the same card and updates its label at handoff. Plan on 20 manual cards. Before enabling [automated routing](upstash-plan.md), check that [five in a row passed without human code fixes](KOJO-RULES.md).

## When is a change ready?

**Every verdict belongs to one commit.** Critic and Witness can work in parallel on the latest commit, identified by its head SHA. The CLI requires a Sentinel verdict for any `flag:*` label on the PR, including `flag:security` and `flag:migration`. A fix or rebase changes the SHA and starts the checks again.

- Witness must record `PASS` for every criterion. A live preview alone can’t satisfy a criterion.
- Critic must approve and Sentinel must clear flagged changes. The branch must include the latest `staging`. Required checks must be green, with no conflicts, unresolved threads or stop flags.
- Once the [readiness checks](guardrails.md#g1-ready-means-proven-on-one-head-sha) pass, Desk sends the packet. Only the human owner merges to `staging`, promotes to `main`, tags releases or runs shared migrations. Recorder audits the outcome.

## Reference

| I want to… | Start here |
| --- | --- |
| Connect my tools | [Architecture and adapters](ARCHITECTURE.md) · [Webhook relay and queue workers](packages/kojo-edge/README.md) |
| Understand a handoff | [Station responsibilities](conventions.md) · [Card labels](linear-labels.md) |
| Limit what an agent can do | [Station permissions](station-security-matrix.md) · [Standing rules](KOJO-RULES.md) |
| Inspect a check | [Gate commands and exit codes](plugins/kojo-skills/README.md#deterministic-gates) · [Guardrails](guardrails.md) |
| Adapt Kojo to a project | [Configuration schema](plugins/kojo-skills/schemas/kojo.schema.json) · [Example setup](examples/) |
| Contribute | [Contribution guide](CONTRIBUTING.md) · [Design language](DESIGN.md) · [Logo](assets/kojo.svg) |
