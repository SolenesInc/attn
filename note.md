Home's Pull Requests card now shows a "Queued #N" tag on a pull request that sits in its repository's GitHub merge queue, next to the CI dot. Its tooltip names the queue entry state (`QUEUED`, `AWAITING_CHECKS`, `MERGEABLE`, `UNMERGEABLE`, `LOCKED`). Pull requests outside a queue look as before.

The 90-second poll asks GitHub for every listed pull request's `mergeQueueEntry` in one GraphQL request. A failed lookup is logged and leaves the tags off for that poll, and never costs the list. Merge-queue state is not shown in the experimental Pull requests view or on mobile.

Before and after, on a mock GitHub:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0702f38cf575b528282f0b9cb23395b427666b68b90b88ca07ec8288b23f3a0f.png)
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a4223bee68011105b1aa7bef85a4343015cc3b62f41f166dc506c568dd97803a.png)
