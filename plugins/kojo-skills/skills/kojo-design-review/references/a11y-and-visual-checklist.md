# Accessibility and visual checklist (reference)

Standard: WCAG 2.2 level AA. Visual rules: the target repo's own design doc. Pinned tool: `@axe-core/cli@4.14.1` (npm latest on 2026-12-12). Automated checks are a smoke test; the keyboard walk and the measured ratios are the proof.

## Contents
1. Split between Critic and Witness
2. Viewports, themes and the screenshot set
3. Contrast (measured)
4. Keyboard and focus
5. Names, roles, landmarks
6. Motion and reduced motion
7. Token diff audit
8. Visual diff rules
9. Report table
10. Common hot spots

## 1. Split between Critic and Witness
| Step | Critic (reads the diff) | Witness (blind, preview only) |
|---|---|---|
| Token audit | yes: `kojo check tokens` | no |
| Primitive reuse | yes: library primitives used, no app-side copies | no |
| Contrast, keyboard, names | spot-check in code (missing accessible names, `outline-none`) | yes: measured on the preview |
| Screenshots | no | yes: before (base branch) and after (head SHA) |

## 2. Viewports, themes and the screenshot set
- Desktop 1440 x 900 and mobile 390 x 844, each in light and dark when the repo has dark mode, at 1x for diffing and 2x for the PR.
- Every screen the criteria name: default state plus each state in the spec (hover, focus-visible, selected, disabled, loading, empty, error).
- Name files `<Cn>-<screen>-<desktop|mobile>-<light|dark>-<before|after>.png`.
- Data: the test identity's seeded data only. Blur or replace any name, email, domain or logo that is not seed data.

Playwright sketch (preview URL of the head SHA; set the theme the way the repo does, by class, media or data attribute):
```ts
for (const vp of [{ width: 1440, height: 900 }, { width: 390, height: 844 }]) {
  for (const theme of ["light", "dark"] as const) {
    await page.setViewportSize(vp);
    await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
    await page.screenshot({ path: "C1-screen-" + (vp.width > 800 ? "desktop" : "mobile") + "-" + theme + "-after.png", fullPage: true });
  }
}
```

## 3. Contrast (measured)
- Text: at least 4.5:1; large text (24 px, or 18.66 px bold) at least 3:1.
- Non-text UI (control borders, meaningful icons, focus rings, data lines in charts): at least 3:1 against adjacent colors.
- Measure from computed colors (devtools picker or axe `color-contrast` results). Translucent or blurred surfaces need the composited pixel, not the class value.
- Measure, never assume: muted text on white, small table headers, accent text on tinted fills, destructive text, dark-mode accent on tinted dark fills, and the focus ring on both themes.

## 4. Keyboard and focus
1. Tab from the browser chrome through the screen: order follows visual order, nothing focusable is invisible, nothing visible is skipped.
2. Every focused element shows a ring; sticky headers do not cover it.
3. Enter and Space activate buttons; Escape closes dialogs, sheets and menus, and focus returns to the trigger.
4. Arrow keys move inside menus, tabs, selects, toggle groups and listboxes.
5. No keyboard trap; a modal keeps focus inside until closed.

## 5. Names, roles, landmarks
- Icon-only buttons have an accessible name; decorative icons are hidden from assistive tech.
- Form controls have labels; errors link with `aria-describedby` and are announced (`aria-live="polite"` or `role="alert"`).
- One `main` landmark, `nav` for navigation, `complementary` for side panels; headings in order without skips.
- Dialogs have a title and, where present, a linked description.
- Status dots and progress bars pair with text or an accessible label.
- Custom interactive elements have an explicit `role` and correct `tabindex`.

## 6. Motion and reduced motion
- With `prefers-reduced-motion: reduce`, no transform animation runs, loaders hold still, and nothing auto-plays longer than 5 seconds.
- Interactive motion stays under 400 ms and can be interrupted.

## 7. Token diff audit (Critic)
`kojo check tokens --base origin/<base>` scans added lines in source and style files and fails (exit 19) on:
- raw hex, `rgb()`, `hsl()` or `oklch()` colors outside the token files (`design.tokenSourcePaths`) and `design.allowedColors` in `kojo.json`;
- arbitrary utility values (`p-[13px]`) not written in the design doc or `design.allowedArbitraryValues`;
- `transition-all`, and `outline-none` on a line without `focus-visible`;
- every `boundaries.forbiddenPatterns` rule in `kojo.json` (banned imports and the like);
- a token file change without a design doc change in the same diff.
Each finding prints the file, the rule and a `FIX:` line.

## 8. Visual diff rules
- Baseline: the same screen and state on the base branch, captured before the change.
- Compare by image diff, never by eye. Every changed region maps to a criterion; an unexplained change fails.
- Never edit the baseline or the harness to make a diff pass.

## 9. Report table
| Cn | Check | Desktop light | Desktop dark | Mobile light | Mobile dark | Evidence |
|---|---|---|---|---|---|---|
| C2 | contrast of row text | 7.1:1 PASS | 6.4:1 PASS | 7.1:1 PASS | 6.4:1 PASS | axe run link, screenshots |
Then: axe violation count per mode, the keyboard walk, token findings, and What did not run.

## 10. Common hot spots
- Translucent headers over scrolling content: contrast changes with what scrolls beneath.
- Very small label sizes the design doc allows: still need 4.5:1.
- Icon chips that carry meaning: 3:1 applies.
- Paired actions (Accept and Skip): both reachable by keyboard and named.
- Dark mode gaps: a missing dark pair shows as white on white.
