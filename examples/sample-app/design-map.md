# Sample design map (instance adapter for kojo-design-system)

Every value on this page is a placeholder for a fictional app. Copy the structure and replace the values with your own.

`DESIGN.md` in your app repo is the source of truth. When this page disagrees with it, fix this page and open a `kojo-lessons` note.

- **Generic skill:** `plugins/kojo-skills/skills/kojo-design-system`
- **Machine-readable values:** `design` in [kojo.json](kojo.json)

## 1. Where tokens live

- `apps/sample-app/app/globals.css` holds the color, radius and shadow tokens.
- `apps/sample-app/lib/constants/theme.ts` holds values that code reads.
- A new token needs a row in the `DESIGN.md` decisions log in the same PR (G11).

## 2. Color tokens

| Token | Light | Dark | Role |
|---|---|---|---|
| `--background` | white | near black | Page |
| `--foreground` | near black | white | Text |
| `--muted` | light gray | dark gray | Quiet fills |
| `--accent` | blue | light blue | Interactive and active states |
| `--destructive` | red | dark red | Errors and destructive actions |
| `--border` | light gray | dark gray | Borders |

## 3. Accent usage

Use the accent only for interactive or active states.

| Context | Classes |
|---|---|
| Focus ring | `focus-visible:ring-2 focus-visible:ring-accent` |
| Primary button | `bg-accent text-white` |
| Selected row | `bg-accent/10 text-accent` |

## 4. Neutrals and semantic colors

- **Neutral scale:** `zinc`. Do not mix in `gray` or `slate`.
- **Status:** green for success, amber for warning, red for error, blue for information.
- Show status in text as well as color.

## 5. Typography

- **Font:** the system sans font.
- **Sizes:** `text-xs` for labels, `text-sm` for controls, `text-base` for body text, `text-xl` for page titles.
- **Weights:** `font-normal` for body text, `font-medium` for controls, `font-semibold` for headings.

## 6. Spacing and layout

- **Base unit:** 4 px.
- **Gaps:** `gap-2` in forms, `gap-4` in cards, `gap-6` between sections.
- **Page padding:** `p-4` on mobile, `p-6` on desktop.

## 7. Radius

Use `rounded-md` for controls, `rounded-lg` for cards and `rounded-full` for avatars.

## 8. Shadows and surfaces

- Cards use a border and no shadow.
- Menus and dialogs use `shadow-md`.

## 9. Buttons, badges and inputs

- **Button variants:** `primary`, `secondary`, `ghost`, `destructive`.
- **Button sizes:** `sm`, `default`, `lg`.
- **Badge:** the text always names the state.
- **Input:** each field has a visible label and an error message.

## 10. Motion

- Import motion from `motion/react`.
- Keep interactive motion under 300 ms.
- Respect the reduced motion setting.

## 11. Dark mode

Every component supports the `.dark` class. Check contrast in both themes.

## 12. Allowed arbitrary values

`kojo.json` lists the same values. The `tokens` gate rejects any other arbitrary value or raw hex color in app code.

- **Sizes:** `text-[9px]`, `text-[10px]`, `text-[11px]`, `rounded-[18px]`, `min-h-[3.5rem]`
- **Brand colors:** `#0055cc`, `#003380`, `#e6f0ff`, `#b3d1ff`

## 13. Primitives

Look in `packages/ui/src` before you build a component. The sample library has avatar, badge, button, card, dialog, input, menu, select, table, tabs and tooltip.

## 14. Library rules

- Shared UI lives in `@sample/ui`. App code composes it.
- Do not add to the legacy folder `apps/sample-app/components/ui`.
- Extend a primitive with a variant. Do not copy it.
- Icon-only buttons need an `aria-label`.
- App code does not import Radix or cmdk directly.
