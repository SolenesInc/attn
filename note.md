**Chats on an outpost take input again after an update.**

An outpost keeps two things in `mirror.db`: its copy of the home's sessions, and what only the outpost knows about them, such as state, run id, cost and touched files. When a new build's schema differed from the file, attn deleted the file. The update on 2026-12-21 did this on both outposts. Every open agy chat then stayed `launching`, and no ask answer or message reached it.

| | Before | Now |
|---|---|---|
| The schema differs at start | delete the file, start empty | carry the rows into a new file, then swap it in |
| A chat has lost its run id | every state its agent reports is refused | recovery restores the id |
| A chat has lost its run id and its agent has stopped | `launching` for good | `idle`, and the next input starts the agent |

- Chats that are stuck today recover when their outpost starts this build.
- The cost, touched files and turn times that the update erased do not come back.
- If the rows cannot be carried, the file still starts empty, so a bad mirror never stops the daemon from starting.
