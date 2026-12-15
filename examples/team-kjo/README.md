# Linear team KJO instance

The tracker team key is **config, not code**. It lives in one place: `repo.issueKeyPattern` in `kojo.json`.

| Setting | Value |
|---|---|
| **Linear team key** | `KJO` (`repo.issueKeyPattern` is `^KJO-[0-9]+$`) |
| **Linear team id** | `adapters.tracker.options.teamId` |
| **Linear API key** | env var `LINEAR_API_KEY` (name only, never the value) |
| **Branch names** | `kojo/KJO-<id>-<slug>`, for example `kojo/KJO-12-fix-login` |

## Use it

- New repo: `kojo init --team KJO` writes the pattern. Or copy `kojo.json` here to your repo root.
- Existing repo: edit `repo.issueKeyPattern`, then run `kojo config`.
- Another team later: change the pattern. No code or doc edit is needed.
