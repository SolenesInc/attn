The merge-queue tag from 67f74c5c8 only reached the native Home card. With `views_enabled` on (Erika's setting), Home's Pull requests tile is the shipped view fed by the daemon's `pull-requests` data set, which had no queue field, so the rows showed CI dots and nothing else.

Now each row of that set carries `queue_said` ("Queue #7"), and the shipped view puts it before the CI mark. The word is "Queue" because the view renderer draws "Queued" as a state dot.

Before (views on, three PRs queued, no tag): ![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/83176c6a6eeca66c321a6fbf7305b02a97ec587a9b5c183faeef574fce4379e1.png)
After: ![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5acf1d40b3b0401b965227c078fbffd1fa61eb83aca2caecfd2e31557c4eba60.png)
