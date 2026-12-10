# Linear label setup

Create a label group named **`factory`** on your designated Linear team (for example, `DESK`). Do not modify your team's existing workflow states (`Triage`, `Backlog`, `Todo`, `In Progress`, `Done`, `Canceled`, `Duplicate`).

## Label taxonomy

| Kind | Labels | Set by |
|---|---|---|
| **Route** | `route:bug`, `route:small`, `route:large`, `route:product` | Desk |
| **Tier** | `tier:0`, `tier:1`, `tier:2` | Desk (from deterministic rules, not a model) |
| **Flags** | `flag:security`, `flag:migration`, `flag:perf` | Desk or Spec (only Spec may add; nobody removes) |
| **Station** | `station:spec`, `station:maker`, `station:critic`, `station:witness`, `station:recorder` | The station handing off (or Conveyor) |
| **Origin** | `origin:proactive` | Desk, for scanner-raised or Watch-raised cards |

## Rules

1. **Exactly one `station:*` label at a time.** The `station:*` label is the baton.
2. **Flags are additive only.** Desk or Spec may add `flag:security`, `flag:migration`, or `flag:perf`; no station may remove a flag once set.
3. **Plan gate triggers.** Any card with `tier:2`, `route:large`, or `route:product` pauses after Spec for the Owner's explicit plan approval before Maker starts.
4. **Sentinel triggers.** Any card with `flag:security` or `flag:migration` automatically invokes Sentinel alongside Critic on the same SHA.
