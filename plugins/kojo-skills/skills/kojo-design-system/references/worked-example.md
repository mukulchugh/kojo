# Worked example: a status column on a list screen

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js and Tailwind app with a `packages/ui` library and a `DESIGN.md`.

**Card:** add a "Last run" status column to the jobs list.

**Design map:** doc `DESIGN.md`; tokens `apps/web/app/globals.css` (CSS variables, Tailwind v4 `@theme`); library `@app/ui`; dark mode by `.dark` class; banned `react-hot-toast` (use `notify`); allowlist `text-[11px]`.

**Token and primitive plan:**
| Element | Primitive | Variant and size | Tokens | Why |
|---|---|---|---|---|
| Status cell | `Badge` | `variant="dot"`, `sm` | `success`, `warning`, `destructive` | doc: dense status is a dot badge with a text label |
| Relative time | text in the cell | `text-xs` | `text-muted-foreground` | secondary text token |
| Header cell | `Table` header | standard | `text-[11px] uppercase tracking-wide` | documented header style |

**Refused:** a new colored `<span>` with `bg-[#ecfdf5]` (raw value, not a token) and a `gray-500` timestamp (the canonical neutral is `zinc` and `text-muted-foreground` exists).
**Dark mode:** `Badge` and `Table` already switch with the tokens.
**Check:** `kojo-check.py tokens --base origin/staging` exit 0.
**What did not run:** mobile layout of the new column (handed to `kojo-ui-craft`).
