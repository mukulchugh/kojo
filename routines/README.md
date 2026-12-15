# Routines

Portable routine specs. Each file has a schedule (cron, UTC) or trigger, the owning station, a generic prompt, and the adapter slot it needs. Placeholders in double braces come from `kojo.json` (`{{repo.name}}`, `{{repo.defaultBaseBranch}}`, `{{repo.ownerHandle}}`, `{{repo.maxWipPrs}}`, `{{team}}`, `{{adapters.<slot>.kind}}`).

| Routine | Station | Schedule (UTC) | Needs |
|---|---|---|---|
| watch-prod-signal-poll | watch | `*/30 * * * *` | signals, tracker |
| recorder-daily-digest | recorder | `30 3 * * *` | tracker, vcs |
| recorder-weekly-audit | recorder | `0 4 * * 1` | tracker, vcs |
| foreman-weekly-sweep | foreman | `0 5 * * 1` | vcs, tracker |
| intake-poll | desk | `*/15 * * * *` | tracker |
| stale-card-nudge | desk | `0 */4 * * *` | tracker, vcs |

## Use

- `kojo routines list`: the specs.
- `kojo routines print <cron|claude-code|grok-bot|github-actions>`: ready-to-paste forms with this repo's values filled in.
- `kojo routines install <runtime>`: writes the forms under `.kojo/routines/<runtime>/` in the target repo. GitHub Actions workflows are written as files only; the owner reviews and moves them. Kojo never pushes a workflow.
- `kojo init --routines <runtime>` installs them during setup; `kojo doctor` warns about any routine that is missing.
