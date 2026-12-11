---
name: kojo-ui-quality
description: "Sets the UI quality floor (contrast, spacing, type, states, responsive, copy, design tokens), the patterns to refuse, and a bounded two-round inspection loop with per-criterion screenshots. Use when a card changes a user interface: writing UI criteria, building or reviewing UI, or capturing visual proof. Do not use for non-UI cards, for open-ended design exploration (the full Impeccable install), or as a substitute for Witness verdicts (kojo-witness-proof)."
---

# Kojo UI Quality

Station: Maker and Critic on UI cards, Witness (visual proof), Spec (UI criteria).
Credit: condensed from Impeccable by Paul Bakaus, https://github.com/pbakaus/impeccable (Apache License 2.0), the `impeccable` skill and its `craft-floor` reference. Changes: heavily shortened, rewritten for Kojo, design generation and the Impeccable CLI removed.

## Contract

- **Inputs:** the frozen spec's UI criteria and any pinned fonts, palettes or materials; `DESIGN.md` tokens; the PR preview for a named SHA.
- **Output:** a floor checklist result (pass or fail per line) for desktop and mobile, screenshots per criterion, and a visual diff against staging.
- **Invariants:** the brief wins; refinement preserves, redesign replaces; no new style value outside the token file unless the same PR updates it first (G11); proof is on the preview of a named SHA, LIVE is never PASS (G8); at most two inspection rounds.
- **Terminal states:** `PASS` (every floor line passes on the SHA) or a `needs-mukul` note for copy, claims or a design call only the owner can make.

## Pick the mode

Persuade (marketing), operate (app, dashboards, settings), read (docs), experience (showcases). In operate mode, scanability and consistency beat expression.

## Floor (check on the built result, desktop and mobile together)

- Contrast: body text at least 4.5:1, large text at least 3:1.
- Spacing: tight groups, generous separation, more space above a heading than below.
- Type: body line length 65 to 75 characters, real copy at every breakpoint, no overflow.
- States: hover, focus, disabled, loading, error, empty. Keyboard works.
- Copy: controls name their action. Errors name the problem and the fix.
- Browser surfaces: focus rings, selection and scrollbars follow the palette.
- Tokens (G11): every color, spacing, font and style value comes from the token file.

## Refuse unless the brief earns it

Nested cards. Same-size icon-heading-text cards as page structure. Gradient text. Decorative glass. Colored side borders on cards. A modal when nothing needs interrupting. Emoji standing in for icons. Gray text on colored surfaces. Section numbers with no meaning.

## Proof loop (bounded)

Build fully. Inspect once (desktop and mobile, one batch). Fix everything it shows in one batch. Confirm with at most one more round. Stop.

## Checks

```bash
# New raw style values outside the token file (expect no output, or a token-file change in the same diff)
git diff origin/staging...HEAD -U0 -- '*.tsx' '*.jsx' '*.css' '*.scss' | grep -E '^\+' | grep -Eo '#[0-9a-fA-F]{3,8}\b|\b[0-9]+px\b' | sort -u
git diff --name-only origin/staging...HEAD | grep -E 'DESIGN\.md|tokens?\.' || echo "token file untouched"
```

Contrast is measured (browser devtools or an axe run), never eyeballed.

## Failure modes

- Redesigning when the card asked for a fix.
- Open-ended polishing past round two.
- Hardcoding a hex or pixel value next to an existing token.
- Screenshots from production or another SHA offered as proof.

## Never

Add claims or copy the owner did not approve. Use unlicensed fonts or images.
