# Sample design map (instance adapter for kojo-design-system)

Source of truth: `your-org/sample-app` `DESIGN.md`, `packages/ui/AGENTS.md`, `apps/sample-app/components/AGENTS.md` and `apps/sample-app/components/ui/AGENTS.md`, read on `staging` on 2026-12-12. When this page and `DESIGN.md` disagree, `DESIGN.md` wins and this page is stale: open a `kojo-lessons` note. Kojo's generic skill is `plugins/kojo-skills/skills/kojo-design-system`; this file is the sample org's filled-in design map, and `kojo.json` (in `examples/sample-app/` of the Kojo repo, and `examples/sample-app/kojo.json` here) is the one Kojo file to commit at the sample-app root.

## Contents
1. Where tokens live
2. Color tokens (light and dark)
3. Indigo usage map
4. Neutrals and semantic colors
5. Typography
6. Spacing and layout
7. Radius
8. Shadows and surfaces
9. Buttons, badges, inputs
10. Motion tokens
11. Dark mode
12. Documented arbitrary values (allowlist)
13. Primitives inventory
14. Library rules

## 1. Where tokens live
- `apps/sample-app/app/globals.css` is the whole Tailwind configuration (CSS-first, no config file). Token values are HSL CSS variables.
- Class scanning is explicit: only `@source` folders generate classes (the app's `app/` and `components/`, `packages/ui/src`, Streamdown's `dist`). A class written only in `apps/sample-app/lib` does not exist.
- Default Tailwind color names carry fixed hex values in `@theme`; each text size has a fixed line height.
- Gradients are written `bg-linear-to-*/srgb` (without `/srgb` the blend is OKLab and mid tones differ).
- A new token means editing `globals.css` and adding a row to the `DESIGN.md` Decisions Log in the same PR (G11).

## 2. Color tokens (light and dark)
| Token | Light (HSL) | Dark (HSL) | Role |
|---|---|---|---|
| `--background` | 0 0% 100% | 0 0% 3.9% | page |
| `--foreground` | 0 0% 3.9% | 0 0% 98% | text |
| `--primary` | 0 0% 9% | 0 0% 98% | near-black primary |
| `--secondary`, `--muted` | 0 0% 96.1% | 0 0% 14.9% | quiet fills |
| `--muted-foreground` | 0 0% 45.1% | 0 0% 63.9% | secondary text |
| `--accent` | 239 84% 67% | 239 84% 67% | indigo brand accent |
| `--destructive` | 0 84.2% 60.2% | 0 62.8% 30.6% | red |
| `--border`, `--input` | 0 0% 89.8% | 0 0% 14.9% | hairlines |
| `--ring` | 239 84% 67% | same | focus ring (indigo) |
| `--radius` | 0.5rem | same | 8 px default |

Shell: `.grain-bg` paints `#fafafa` behind a single white content card (`cardSurface` in `packages/ui/src/primitives/selected-surface.ts`; dark `border-neutral-800 bg-zinc-900`).

## 3. Indigo usage map
Indigo appears only on interactive or active states, never as decoration.
| Context | Classes |
|---|---|
| Focus ring | `focus-visible:ring-indigo-500` |
| Primary button | `bg-linear-to-b/srgb from-indigo-500 to-indigo-600` |
| Active or selected (universal) | `bg-indigo-50/80 text-indigo-700 border border-indigo-200/60 shadow-xs`, dark `dark:bg-indigo-900/40 dark:text-indigo-300 dark:border-indigo-700/50` |
| Hover row | `bg-indigo-50/60` |
| Active tab underline | `border-indigo-600` |
| Checkbox checked | `bg-indigo-600 border-indigo-600` |
| Switch checked | `bg-linear-to-b/srgb from-indigo-400 to-indigo-600` |
Exceptions that are not indigo: the CommandBar selected row is flat neutral (`bg-neutral-50 border-neutral-200/60`); sidebar counts are neutral `Badge variant="secondary" size="count"`; `ScrollArea` thumbs are zinc. The agent canvas alone uses node-type hues (emerald trigger, sky lookup, amber action, violet condition, rose approval, fuchsia skill step); new hues go into `SELECTED_RING` as full literal classes.

## 4. Neutrals and semantic colors
- Neutral scale is **zinc** (not gray, not slate): 50 disabled and lightest, 100 table header and input glass, 200 borders, 300 checkbox border, 400 muted text, 500 secondary text, 600 field labels, 700 primary text on light, 800 dark surfaces, 900 darkest.
- Semantic: success `emerald-500/600`, error `red-500/600`, warning `amber-500/600`, info `blue-500/600`, AI `indigo to violet to purple` gradient, neutral trend `zinc-500`.
- Decision buttons: `approve` flat `bg-lime-200 text-lime-950 border-lime-300`; `destructive` pastel `bg-red-100 text-red-800 border-red-200`; text-only `approve-text` (`text-indigo-600`) and `destructive-text` (`text-red-700`). Bright red-500 or emerald-500 fills are not used for buttons.
- Health scale: 1 to 33% rose, 34 to 66% amber, 67 to 99% indigo, 100% green.

## 5. Typography
- Font: Mona Sans via `next/font/google`, variable `--font-mona-sans`, body `font-sans antialiased`.
- Sizes: `text-xs` 12 px (tooltips, tabs, badges), `text-sm` 14 px (base UI size), `text-base` 16 px (dialog title), `text-lg` 18 px, `text-xl` 20 px, `text-2xl` 24 px (stat figures). Documented small sizes: `text-[9px]`, `text-[10px]`, `text-[11px]` (see section 12).
- Weights: `font-normal` body, `font-medium` most UI, `font-semibold` headers and dialog titles, `font-bold` sidebar app name only.
- Tracking: `tracking-widest` table headers, `tracking-wider` badges and group headers, `tracking-tight` headings.

## 6. Spacing and layout
- Base unit 4 px, comfortable density: `gap-1` icon gap, `gap-1.5` button icon and text, `gap-2` form fields, `gap-3` card sections and table cells, `gap-4` layout and card padding, `gap-6` panel padding, `gap-8` between chat messages.
- `space-*` is redefined: the gap goes before every item after the first, skipping `[hidden]` ones.
- Page padding: shell to card `pt-1 pl-1 pr-2 pb-2`; breadcrumbs `pl-6 pr-2 h-14`; dashboard and settings `p-6`; PageSubHeader `px-6 py-3 min-h-[3.5rem]`; table header cells `px-5 py-3`, body cells `px-5 py-2.5`; Card `p-4` default, `p-3` sm, `p-6` lg.
- Shell: sidebar 80 px collapsed, 224 px expanded (spring); right panel `RIGHT_PANEL_WIDTH = 400px`; content scroll region is `[data-layout-scroll]`.
- Read-mode reports: verdict first; contents rail collapses at 1080 px; decision matrices stack as labeled cards at 740 px; print is a first-class mode (complete without chrome).

## 7. Radius
`rounded-full` avatars, pills, switches; `rounded-[18px]` toast; `rounded-3xl` main content card and Ask; `rounded-2xl` chat composer; `rounded-xl` dialog, sheet, CommandBar, EmptyState, widget cards; `rounded-lg` (8 px, default) buttons, inputs, dropdowns, popovers, cards; `rounded-md` badges, dropdown items, checkbox, skeleton; `rounded-sm` tight elements.

## 8. Shadows and surfaces
- Signature: every elevated surface carries an inset top-edge highlight `inset 0 1px 0 rgba(255,255,255,X)`; X runs 0.05 (dark glass), 0.2 (primary button), 0.6 (default button), 0.75 (user bubble), 0.9 (switch thumb).
- Floating surfaces (menus, selects, popovers, hover cards, tooltips, setup checklist) sit on `cardSurface`: hairline border, white fill, soft 8 px shadow. No glass or heavier shadow.
- Glass is the system language for toasts (`bg-white/90 backdrop-blur-md`), table headers (`bg-white/50 backdrop-blur-xl`), glass inputs, dashboard cards, PageSubHeader. Dark glass `rgba(24,24,27,0.80)` with zinc-700 borders at 40 to 60%.
- The documented shadow strings in `DESIGN.md` "Complete Shadow Reference" are the only allowed `shadow-[...]` values (section 12).

## 9. Buttons, badges, inputs
- `Button` variants: `default`, `primary`, `primary-pill`, `forest` (auth and setup only), `secondary`, `ghost`, `link`, `accent`, `destructive`, `success`, `soft`, `soft-accent`, `outline`, `rainbow`, `rainbow-rounded`, `approve`, `destructive-text`, `approve-text`; `shape="pill"` rounds any variant.
- Sizes: `xs` h-7, `sm` h-8, `default` h-9, `lg` h-10, `xl` h-11, plus `icon-*` squares. Toolbar icon buttons: `size="icon-sm" variant="ghost" aria-label="..."`.
- `Badge`: 10 flat variants, 12 glass variants, sizes `sm`, `default`, `lg`; `variant="plain"` and `dot` for dense table status; the text always says the state.
- Inputs: `default`, `outline`, `glass`, `ghost`, `error` (`bg-red-50 border-red-200`), `success`; focus `focus-visible:ring-2 focus-visible:ring-indigo-500 focus-visible:ring-offset-0`.
- Dialogs: title only, description in an info tooltip (`DialogDescription`), header and footer `py-3`, footer buttons `size="sm"` right-aligned; `display="text"` only when the paragraph is the content.

## 10. Motion tokens
- Library: `motion/react` only, never `framer-motion`. `MotionConfig reducedMotion="user"` is mounted once in the root layout.
- Springs: `SPRING_FAST` (stiffness 400, damping 25), `SPRING_SMOOTH` (300, 30, mass 1), sidebar (300, 30). Constants are local to each file.
- Durations: enter 200 ms `cubic-bezier(0, 0, 0.2, 1)`, exit 150 ms `cubic-bezier(0.4, 0, 1, 1)`, state change 150 ms `cubic-bezier(0.4, 0, 0.2, 1)`. Never over 400 ms for interactive UI.
- Lists stagger with `staggerDelay(index)` from `@sample/ui` (capped at 0.3 s total); never a raw `index * n` delay. Cached revisits draw at once (`useEnterOnce`).

## 11. Dark mode
Class based: `dark:` applies under `.dark`, except inside a `.light` subtree. Every component has dark mode. `bg-white` pairs with `dark:bg-zinc-900`; `bg-zinc-50` with `dark:bg-zinc-800`; inset highlights drop to 0.03 to 0.05; active states use the dark row of section 3.

## 12. Documented arbitrary values (allowlist)
These appear in `DESIGN.md` and are allowed; `kojo-check.py tokens` uses the same list. Any other `-[...]` value or raw hex in app code fails.
- `text-[9px]`, `text-[10px]`, `text-[11px]`, `rounded-[18px]`, `min-h-[3.5rem]`.
- Forest brand values (auth and setup only): `#2f6b4f`, `#1a3a2a`, `#e9f1ec`, `#bfd5c8`.
- `shadow-[...]` strings listed in `DESIGN.md` "Complete Shadow Reference" and `cardSurface`.
- Shell paint `#fafafa` (`.grain-bg`) lives in `globals.css`, the token file.

## 13. Primitives inventory (`packages/ui/src/primitives`)
accordion, alert, alert-dialog, avatar, badge, button, calendar, card, category-header, chart-legend, chart-tooltip, code-block, command, dashboard-card, dialog, dropdown-menu, form-elements, hover-card, icon-chip, info-box, info-tooltip, inline-reference-link, input, kbd, label, list-item, modal-layer-guard, multi-select, option-button, pagination, popover, progress-badge, scroll-area, select, selected-surface, separator, sheet, skeleton, slider, sparkline, switch, table, tabs, text-shimmer, time-input, toggle-group, tooltip, virtual-list. Components: command-bar, confirm-dialog, data-state, empty-state, error-boundary, filter-picker, form-dialog, animate-loader, logo, search-toolbar, sidebar, timeline and more in `packages/ui/src/components`.

## 14. Library rules
- Every UI element lives in `@sample/ui`; app code composes it. `apps/sample-app/components/ui` is legacy: add nothing, import nothing new, fold toward the library when touched.
- One component per concept: a difference is a CVA variant or typed prop, never a copy, restyle wrapper or long `className` override. Keep variants few and used.
- Components use `React.forwardRef`, a `cva()` object next to the component and `cn()`; polymorphic parts take `asChild`.
- Icon-only buttons take `aria-label`; custom interactive elements use `tabIndex={disabled ? -1 : 0}` and an explicit `role`.
- A new modal-style primitive mounts `ModalLayerGuard`.
- People render with `Avatar` resolved through `useUser(id)` or `useUsers(ids)`; record links use `IntentLink`.
- No raw HTML controls and no direct Radix, cmdk or sonner imports in app code.
