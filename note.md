**Drop a file on an agent, wherever it runs.** Drop any file on a chat or a terminal, or paste a copied one, and attn copies it to the agent's machine and gives the agent its path. A chat names the path in the message where you put the file, and a terminal gets the path typed, with no Enter. Before, a file dropped on an agent on an outpost could not be read there.

- Progress shows on the chat's file chip and on the terminal. A chat message sent early waits as "Sending", and Take back returns it to the composer. A failed copy says why.
- A picture pasted into a terminal on another machine goes the same way. Its attachment has a new owner kind, `terminal`, and attn forgets it when the terminal closes.
- Removing a file does not stop a copy that has started, because `file_bring` has no cancel.

The recording runs stand-in agents on a Linux outpost: a 120 MB PDF and a pasted picture in a terminal, then a 300 MB PDF in a chat.

![Dropped files read on an outpost](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d8469638e9744c52cc5959ceb956fe75501b6ea529618cb7d10752bbf5a84729.mp4)
![A chat message waits for its file](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4a32f93e8c75b347ad0f2a18e06508f503656d8f05c2e000a9e23635da0a934c.png)
