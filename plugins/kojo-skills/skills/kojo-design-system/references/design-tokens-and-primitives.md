# Design tokens and primitives (reference)

How to discover any repo's design system before touching UI. The repo's own design doc always wins over this page. Standard: WCAG 2.2 AA for contrast.

## Contents
1. Find the sources of truth
2. Write the design map
3. Color tokens and surfaces
4. Typography scale
5. Spacing, layout and radius
6. Elevation and shadows
7. Light and dark
8. Component primitives
9. Responsive and contrast floor
10. Zero magic values
11. Repo config for the tokens gate
12. When nothing fits

## 1. Find the sources of truth
Search in this order and stop at the first that answers:
1. `docs.designGuide` in `kojo.json` (and `design.tokenSourcePaths`, `design.componentLibraryPaths`).
2. `DESIGN.md`, `docs/design*.md`, `docs/ui/`, a design-system folder, or the UI package README.
3. Folder guides: `AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md` near the components.
4. The token file: `globals.css` or `tokens.css` (CSS custom properties), `@theme` blocks (Tailwind v4), `tailwind.config.*` (Tailwind v3), `tokens.json` (Style Dictionary), a theme object (styled-components, MUI, Chakra), or SCSS variables.
5. The component library: a workspace package (`packages/ui`), `components/ui`, or an imported kit. List its exports.
6. Storybook stories, if present, for the canonical variants.

Commands:
```bash
git ls-files | grep -iE '(^|/)(DESIGN|design-system|tokens?|theme)[^/]*\.(md|css|scss|json|ts)$|tailwind\.config'
grep -rlE -- '--[a-z-]+:' --include=*.css . | head
git ls-files | grep -E '(^|/)(packages/ui|components/ui)/' | head -50
```

## 2. Write the design map
Post it once on the card (later stations reuse it):
| Item | Value |
|---|---|
| Design doc | path and last-modified commit |
| Token file | path, format |
| Library | package or folder, how to import |
| Theme mechanism | class on root, media query, data attribute |
| Banned | imports and patterns the doc forbids |
| Allowlist | arbitrary values the doc documents |

## 3. Color tokens and surfaces
- Use semantic tokens (`--background`, `--foreground`, `--muted`, `--primary`, `--destructive`, `--border`, `--ring`) or the scale classes mapped to them.
- One neutral scale. If the doc names one (zinc, slate, gray, neutral), never mix in another.
- An accent color usually has one job (interaction, brand, or status). Read the doc's usage map before using it as decoration.
- Status colors pair with text that says the state; color alone never carries meaning.
- Surfaces: page, card, popover, overlay. Use the token for each, not a hand-picked white or gray.

## 4. Typography scale
- Use the scale steps (`text-xs` to `text-2xl` or the repo's names) and the documented weights.
- The base UI size is usually 14 or 16 px; dense tables may document a smaller step. Never invent `text-[13px]`.
- Line height and tracking come with the step; override only where the doc says.
- Numbers in tables and comparisons use tabular figures.

## 5. Spacing, layout and radius
- Spacing comes from the scale (often a 4 px base). Gaps inside a group are smaller than gaps between groups.
- Radius: one default (often 6 to 8 px) plus documented larger steps for dialogs and cards and `full` for pills.
- Layout widths, sidebars and panel sizes are constants in code or the doc; reuse them.

## 6. Elevation and shadows
- Use the documented shadow tokens. A `shadow-[...]` string is allowed only when it appears in the design doc.
- Floating surfaces (menus, popovers, tooltips) share one surface style; do not invent a heavier one.

## 7. Light and dark
- Find the mechanism: a `.dark` class, `prefers-color-scheme`, or `data-theme`.
- Every new surface, border and text color needs its dark pair. Prefer tokens that switch automatically over paired utility classes.
- Check contrast in both themes (section 9).

## 8. Component primitives
- Reuse first: button, input, select, dialog, sheet, popover, dropdown, tooltip, tabs, table, badge, skeleton, empty state, toast or notification helper.
- A visual difference is a variant or typed prop in the library, never a copy, wrapper restyle or long `className` override.
- If the repo wraps a vendor library (Radix, Headless UI, MUI), app code imports the wrapper.
- Use the repo's notification helper and motion library; the doc or `bannedImports` names the ones to avoid.
- Icon-only buttons need an accessible name.

## 9. Responsive and contrast floor
- Check at desktop 1440 x 900 and mobile 390 x 844 at minimum, plus any breakpoint the doc names.
- Text contrast at least 4.5:1 (3:1 for large text); UI parts and focus rings at least 3:1. Measure, never eyeball.
- Touch targets at least 24 by 24 CSS px (WCAG 2.5.8), 44 px for primary mobile actions.

## 10. Zero magic values
- No raw hex, rgb or hsl in components. No arbitrary utility values unless the design doc lists them.
- Need a new value? Add the token to the token file and a row to the design doc in the same PR, then use it.
- `kojo-check.py tokens` enforces this on added lines.

## 11. Repo config for the tokens gate
Everything lives in `kojo.json` at the repo root (schema: the plugin's `schemas/kojo.schema.json`). Only the owner edits it.
```json
{
  "docs": { "designGuide": "DESIGN.md" },
  "design": {
    "tokenSourcePaths": ["app/globals.css"],
    "allowArbitraryColors": false,
    "allowedArbitraryValues": ["text-[10px]"],
    "allowedColors": [],
    "warnPatterns": [{ "id": "second-neutral", "pattern": "bg-gray-[0-9]+", "paths": ["**/*.tsx"], "message": "use the canonical neutral" }]
  },
  "boundaries": {
    "forbiddenPatterns": [{ "id": "old-toast", "pattern": "from ['\"]old-toast['\"]", "paths": ["**/*.{ts,tsx}"], "message": "use the repo's notify helper" }]
  }
}
```
Any `-[...]` value written in the design doc is allowed automatically. A forbidden pattern fails `tokens` (exit 19) with its `message` as the `FIX:`; a warn pattern only prints.

## 12. When nothing fits
Write two options (closest existing variant, or a new variant with its token rows) with a one-line cost each, and stop at `needs-owner`.
