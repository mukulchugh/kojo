---
name: kojo-packet
description: Build the one-screen merge packet for the owner once Witness reports every criterion PASS on a SHA.
---

Load the `kojo-merge-packet` skill. Run `kojo-check.py ready` with the head SHA and the Critic, Witness (and Sentinel, if flagged) SHAs from the card. Write the packet only on exit 0; otherwise list the reasons and send the card back. Do not merge, run migrations, tag or deploy.
