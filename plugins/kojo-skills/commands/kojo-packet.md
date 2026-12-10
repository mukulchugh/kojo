---
name: kojo-packet
description: Build the one-screen merge packet for the owner once Witness reports every criterion PASS on a SHA.
---

Load the `kojo-merge-packet` skill. Confirm the branch is on the latest origin/staging and that Critic, Sentinel (if flagged) and Witness all passed the same SHA. Then write the packet. Do not merge, run migrations, tag or deploy.
