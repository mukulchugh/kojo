# Worked example: which axe CLI version to pin

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. Kojo has not run a live card yet. Real artifacts used: npm registry reads of `@axe-core/cli` on 2026-12-12 (`latest` is 4.14.1; 4.13.0 also exists).


**Question:** which `@axe-core/cli` version should `kojo-design-review` pin? **Decision it feeds:** the pinned command in the skill's Checks.

**Web run (public sources only, no private connectors):**
- `https://registry.npmjs.org/@axe-core/cli/latest` returned version 4.14.1 (read 2026-12-12).
- `https://registry.npmjs.org/@axe-core/cli/4.13.0` returned 200 (exists; another public skill pins it).

**Private run:** none needed (no customer or business data involved).

**Answer (2 lines):** pin 4.14.1, the current `latest`. Re-check on model or tool upgrades through `kojo-lessons`.
**Confidence:** high for "exists and is latest today"; unverified for behavior differences from 4.13.0 (release notes not read).
Sources: npm registry, read 2026-12-12.

**What did not run:** no changelog diff between 4.13.0 and 4.14.1.
