# Third-party notices

The `kojo-skills` plugin contains original Kojo writing and text adapted from the works below. Each adapted skill names its source on a `Credit:` line.

## mattpocock/skills (MIT)

Copyright (c) 2026 Matt Pocock. https://github.com/mattpocock/skills
License text: [licenses/MIT-mattpocock-skills.txt](licenses/MIT-mattpocock-skills.txt)

Adapted into: kojo-grill, kojo-intake-triage, kojo-spec-freeze, kojo-card-split, kojo-build, kojo-review, kojo-diagnose, kojo-inquiry, kojo-architecture-sweep, kojo-handoff, kojo-setup. Ideas from `tdd` also appear in kojo-witness-proof.
Changes: rewritten for Kojo (Kojo tracker cards, frozen specs, base-branch-only PRs, owner-only merges), merged where sources overlapped, and shortened.

## Impeccable by Paul Bakaus (Apache License 2.0)

https://github.com/pbakaus/impeccable
Copyright 2025 Paul Bakaus.
License text: [licenses/Apache-2.0-impeccable.txt](licenses/Apache-2.0-impeccable.txt)

Adapted into: kojo-ui-craft and kojo-design-review (v2.0.0; the former kojo-ui-quality floor and refusals, condensed from the `impeccable` skill and its craft-floor reference).
Changes (Apache-2.0 section 4b): heavily shortened, rewritten for Kojo, design-generation workflow and the Impeccable CLI removed. This is a derivative work, not the Impeccable skill. Impeccable's own NOTICE lists third-party material (platform design references by ehmo, MIT) in its iOS and Android references. Those files were not used here.

## pstack by Lauren Tan (MIT)

Copyright (c) 2026 Lauren Tan. https://github.com/cursor/plugins/tree/main/pstack
License text: [licenses/MIT-pstack.txt](licenses/MIT-pstack.txt)

Adapted into: docs/principles.md (the former kojo-principles skill and its TypeScript reference), docs/writing.md (the former kojo-writing skill), kojo-fanout, kojo-lessons, and sections of kojo-intake-triage, kojo-grill, kojo-spec-freeze, kojo-card-split, kojo-build, kojo-review, kojo-diagnose, kojo-inquiry, kojo-witness-proof, kojo-merge-packet, kojo-handoff, the Engineering section of KOJO-RULES.md and the agent kojo-adversary. Each adapted skill names pstack on its `Credit:` line.
Changes: condensed and rewritten for Kojo, merged into existing station skills, and changed to respect Kojo's rules: nothing merges, no autopilot or stacked PRs, no tool installs, no chat or tracker writes outside the relay, and the owner holds every gate. Shipping, autopilot, stacked-PR, worktree-cleanup, formal-verification, make-bot-ui and ketchup-video material was not used.

## Patterns referenced (no text copied)

The design skills (kojo-design-system, kojo-ui-craft, kojo-design-review) are Kojo original and read each repo's own design doc and component library. They follow checklist patterns from Vercel `web-design-guidelines` (MIT), Addy Osmani `accessibility-engineering` (MIT), Microsoft `frontend-design-review` (MIT) and Emil Kowalski's animation skills (MIT). No text from those works is reproduced, so no licence file is bundled for them.

## Not included

Kojo-original skills (kojo-witness-proof, kojo-merge-packet and the Kojo-specific parts of the rest), rules, agents, commands, hooks and scripts are original to this plugin. The licence for them is the licence of the repository that hosts this plugin. The owner has not chosen one yet.
