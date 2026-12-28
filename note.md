# Open a session's files on the phone, and comment on them

An agent's screen on the phone now has **Files**. It lists the files that the agent edited, opened or sent, and those that its chat or terminal named, the latest first. For a terminal, that is any path in the last 1000 rows. A tap opens one.

![The list of a session's files, in light and in dark with large text](https://land-feed.caketroll.cloud/m/SolenesInc/attn/891221a52d8c0c6f02926a2d097c53724e12777eee71a36c024cb4f91a7a3927.png)

A tap on a path that the agent wrote opens the file too. In a chat, the path of a listed file is a link. A name that is not in the list, such as `other.go` here, stays text.

![Paths in a chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/85863da5fcdd168d9483a97f07fa1698c5c974ed90e1c1b914a615937a7af838.png)

In a terminal, the tap works also when the path goes on over two rows. A tap on `opening-hours…season.md` here opens it from either row. A tap anywhere else does what it did before.

![A path over two rows of a terminal](https://land-feed.caketroll.cloud/m/SolenesInc/attn/02daa2a24154be2ed9140f88857ae011aa95caae629348ea0847ebb48a22db67.png)

A comment on the file goes to that agent, or to the crew member that it runs, and the phone says who got it. A comment written while the computer is away waits on the phone, and Queue names it.

![A comment on a passage, sent, and with large text](https://land-feed.caketroll.cloud/m/SolenesInc/attn/89be6e8dd36a8da62f0e308e2a94129318d7aab91fef49b5d54fe574dd1a6a1c.png)

## Why

The phone could open a file only when an agent had linked it in a chat or an ask. A path in a terminal was dead text.

## How

The home keeps a new table, `session_files`, of what each session itself edited, showed or named. One look into it decides every row, every open and every comment, so a phone gets no other file. The home also refuses hidden files other profiles' Notebooks, and links that lead out of the agent's folder, on the path and on what it resolves to. A tap in a terminal is matched against the list that the phone holds, never guessed from the shape of the words.

Comments use the same threads, ids and delivery as comments on a note.

## Boundaries

- Only files on the agent's own machine that are still there. A closed session shows none.
- Of the files from before this change, the list holds those that the agent edited and those that its terminal still shows.
- A path in a terminal counts from when a phone first found it, so its place in the order is not when the agent wrote it.
- In the desktop app only a Markdown file on that computer shows a comment. For any other file the agent alone gets it, and the phone says so.
- On an outpost, a path that leads out through a link is still listed, and refused when it is opened. When an outpost's attn is older, the phone asks to update it.
- The phone needs Home Gateway api 49. With an older home the list says that attn on the computer needs an update.
