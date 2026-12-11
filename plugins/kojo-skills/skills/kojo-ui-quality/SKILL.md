---
name: kojo-ui-quality
description: "Use when a KOJO card changes a user interface: writing UI criteria, building or reviewing UI, or collecting visual proof. Sets the quality floor, the things to refuse, and how many inspection rounds to run."
---

# Kojo UI Quality

Station: Maker and Critic on UI cards, Witness (visual proof), Spec (UI criteria).
Credit: condensed from Impeccable by Paul Bakaus, https://github.com/pbakaus/impeccable (Apache License 2.0), the `impeccable` skill and its `craft-floor` reference. Changes: heavily shortened, rewritten for Kojo, design generation and the Impeccable CLI removed. The full Impeccable skill stays a separate install for open-ended design work.

Goal: UI that ships clean the first time, with proof.

## Principles

- **The brief wins.** Honor pinned fonts, palettes and materials in the spec.
- **Refinement preserves, redesign replaces.** For a small change keep the existing look, copy and behavior. Ask Spec before changing factual copy or adding claims.
- **Pick the mode from the surface:** persuade (marketing), operate (app, dashboards, settings), read (docs), experience (showcases). In operate mode scanability and consistency beat expression.

## Floor (check on the built result, in one batched round)

- Contrast: body text at least 4.5:1, large text at least 3:1.
- Spacing: tight groups, generous separation, more space above a heading than below.
- Type: body line length 65 to 75 characters, real copy at every breakpoint, nothing overflowing.
- States: hover, focus, disabled, loading, error, empty. Keyboard works. Real content, working controls.
- Responsive: desktop and mobile, together.
- Copy: controls name their action. Errors name the problem and the fix.
- Browser surfaces: focus rings, selection and scrollbars follow the palette.
- Tokens (guardrails G11): no new color, spacing, font or style value outside the token file unless the same PR updates the token file (`DESIGN.md` tokens) first.

## Refuse unless the brief earns it

Nested cards. Same-size icon, heading and text cards as the page structure. Gradient text. Decorative glass. Colored side borders on cards. A modal when nothing needs interrupting. Emoji standing in for icons. Gray text on colored surfaces. Section numbers with no meaning.

## Proof loop (bounded)

Build fully. Inspect once with a batched round (desktop and mobile). Fix everything it shows in one batch. Confirm with at most one more round. Stop. Open-ended polishing costs money and finds less than review does.

## Witness evidence

Attach per-criterion screenshots from the PR preview and the visual diff against staging. LIVE is never PASS: proof is on the preview of a named SHA.

## Never

Redesign when the card asks for a fix. Add claims or copy the owner did not approve. Use unlicensed fonts or images.
