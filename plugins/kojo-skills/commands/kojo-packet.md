---
name: kojo-packet
description: Build the one-screen merge packet for the owner once Witness reports every criterion PASS on a SHA.
---

Load the `kojo-merge-packet` skill. Run `kojo check ready --pr <n> --sha <head> --verdicts <file>` with the recorded verdicts from the card: the Maker verdict (`actor.station` `"maker"`, with its `session` and `modelFamily`), plus the Critic and Witness (and Sentinel, if flagged) PASS verdicts on that head SHA. Write the packet only on exit 0; otherwise list the reasons and send the card back. Do not merge, run migrations, tag or deploy.
