# Worked example: states for a list screen

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical React app with a component library and a `DESIGN.md` that names its motion library and active pattern.

**Card:** rebuild the projects list with search, a create button and row actions.
**Hierarchy:** count and title on the left; search and one "New project" primary button on the right. One primary action on the screen.

**State matrix:**
| Element | Default | Hover | Focus-visible | Selected | Disabled | Loading | Empty | Error | Optimistic |
|---|---|---|---|---|---|---|---|---|---|
| Table row | neutral | subtle fill | ring inside row | doc's active pattern | n/a | 6 row-shaped skeletons | "No projects yet" with New project | inline banner with Retry | Duplicate adds the row at once, rolls back with an error toast |
| New project | primary | primary hover | ring | n/a | while the dialog opens | n/a | n/a | n/a | n/a |
| Search | input | none | ring | n/a | n/a | n/a | "No matches" with Clear search | n/a | n/a |

**Motion:** rows stagger only on first load (capped at 300 ms); the dialog enters in 200 ms and exits in 150 ms; reduced motion drops the scale.
**Responsive:** at 390 px row actions move into a menu (no hover on touch) and the table becomes stacked cards.
**What did not run:** the error state needs an API failure on the preview; Witness forces it with a blocked request.
