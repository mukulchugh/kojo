# UI states and craft (reference)

Generic craft rules for any web UI. The repo's design doc wins on any conflict; read its motion, state and layout sections first.

## Contents
1. Pick the mode
2. Visual hierarchy and scannability
3. State matrix
4. Motion
5. Responsive layout
6. Forms
7. Render-pure components
8. Quality floor
9. Refuse unless the brief earns it
10. Proof loop

## 1. Pick the mode
Persuade (marketing), operate (app, dashboards, settings), read (docs, reports), experience (showcases). Most product screens are operate mode: people live in them for hours, so density, precision and consistency beat expression. Read-mode pages put the answer in the first viewport.

## 2. Visual hierarchy and scannability
- Urgent or decision items first. One primary action per view; everything else is secondary, ghost or text.
- Short bold titles, one line of supporting text, detail collapsed (accordion, tooltip, expandable row). Readers who skim (including readers with ADHD) find the point in one glance.
- One action per item in lists and cards; row actions are consistent across screens.
- Group tightly, separate generously: more space above a heading than below it.
- Numbers in comparisons use tabular figures. Long text truncates with a tooltip; flex children get `min-width: 0`.
- Color carries meaning only, always with text that says the state.

## 3. State matrix
Write one row per interactive element in the PR and check each cell on the preview.

| Element | Default | Hover | Focus-visible | Active or selected | Disabled | Loading | Empty | Error | Optimistic |
|---|---|---|---|---|---|---|---|---|---|
| Button | variant | variant hover | ring | pressed | muted | spinner, same width | n/a | error message | n/a |
| Table row | neutral | subtle fill | ring inside row | active pattern | n/a | row-shaped skeleton | empty state or clear search | inline row error | updates at once, rolls back |
| Input | variant | none | ring | n/a | `disabled` | n/a | placeholder with an example | error style plus message | n/a |
| Toggle | off | subtle | ring | on | muted | pending | n/a | revert plus message | flips at once |

## 4. Motion
- Use the repo's motion library or CSS transitions; the design doc names it.
- Enter about 200 ms (ease-out), exit about 150 ms (ease-in), state change about 150 ms; never over 400 ms for interactive UI.
- Animate `transform` and `opacity`; never `transition: all`. Set `transform-origin` where the element comes from (a menu grows from its trigger).
- Stagger list entry with a capped total (about 300 ms); a cached revisit draws at once.
- Reduced motion: honor `prefers-reduced-motion` (a global motion config or a `motion-reduce` variant); no scale or slide when reduced.
- Interruptible: a second click mid-animation responds; no animation blocks input.
- No purely decorative animation.

## 5. Responsive layout
- Check at 1440 x 900 and 390 x 844 at minimum, plus breakpoints the design doc names.
- Comparison tables may scroll horizontally; action tables become stacked labeled cards on mobile.
- Hover does not exist on touch: never hide essential actions behind it.
- Touch targets at least 24 by 24 CSS px, 44 px for primary mobile actions.
- Sticky headers must not cover the focused element (`scroll-margin-top`).

## 6. Forms
- Every control has a visible label (or an accessible name when icon-only); clicking the label focuses the control.
- Correct `type`, `inputmode` and `autocomplete`; `spellcheck=false` on emails, codes and ids; never block paste.
- Validate on blur and submit; errors sit next to the field and say how to fix it; focus the first error on submit.
- Submit stays enabled until the request starts, then shows progress; warn before leaving with unsaved changes.

## 7. Render-pure components
- No side effects, mutation or ref reads during render; derive values instead of syncing them with effects.
- Hooks at the top level in the same order every render.
- No layout reads (`getBoundingClientRect`) during render; read in effects or handlers.
- If the repo runs React Compiler, do not add `useMemo`, `useCallback` or `React.memo` by habit; follow the repo guide.

## 8. Quality floor (desktop and mobile, light and dark)
- Contrast: text at least 4.5:1, large text and UI parts at least 3:1 (measured in `kojo-design-review`).
- Type: real copy at every breakpoint, no overflow, read-mode line length near 65 to 75 characters.
- States: every applicable row of section 3.
- Copy: controls name their action; errors name the problem and the fix; loading text ends with an ellipsis.
- Tokens (G11): every color, spacing and type value from the token file.

## 9. Refuse unless the brief earns it
Nested cards. Same-size cards as page structure. Gradient text. Decorative glass. Colored side borders on cards. A modal when nothing needs interrupting. Emoji standing in for icons. Gray text on colored surfaces. Accenting one word of a headline. All-caps labels the design doc does not define.

## 10. Proof loop (bounded)
Build fully. Inspect once (desktop and mobile, light and dark, one batch). Fix everything it shows in one batch. Confirm with at most one more round. Hand to `kojo-design-review` for measured proof.
