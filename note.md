⌘⌥N now lists the notes you used recently, the last one first, and makes a new one from the same field. Type to find any note, or to name a new one. Enter opens the best match, and makes a note only when nothing matches or when **New note** is chosen. It works as the list of boards on ⌘⌥B does. A title is optional now, and a new note never takes the place of another: when the name is taken, it gets a number.

One rule covers the things you open or make: ⌘⌥ and a letter opens it, and ⌥ with the same letter picks it in the launcher.

| | Directly | In the launcher |
|---|---|---|
| Note | ⌘⌥N | ⌥N |
| Board | ⌘⌥B | ⌥B |
| Browser page | ⌘⌥P (was ⇧⌘B) | ⌥P (new) |
| Terminal | ⌘T | ⌥T |

⇧⌘B and ⌘⌥W do nothing any more. The editor tile that ⌘⌥N used to open is now **Open the Notebook** in the list of notes. On Linux, notes are on Ctrl+Alt+Shift+N and boards move to Ctrl+Shift+B, which the browser left. The Linux app shows no pages, so its launcher has no Browser page.

Boards on the left, notes on the right. The rows, keys and footer are the same, and notes add the folder a new one goes in:

![Boards and notes](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2e96d7a7200a9917407f7a4b627a37d271f0cf44a172f4ea139e34fac5a83cf2.png)

Finding a note, then going to the browser from the launcher:

![Finding a note](https://land-feed.caketroll.cloud/m/SolenesInc/attn/41585b5e6e070694d41d598f77994a1f6360a03bade403ef7dd39a0dd4981e37.mp4)

The cheat sheet starts with the four things together:

![Cheat sheet](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4c0bc67c35003252c17d1a7b70247b24d21d9070b0624f4628b8d493a20f4583.png)

Both lists are one piece of code now, so they cannot drift apart. It asks notes or boards only for what differs: the names, how to find one, and how to make one. Notes come from the Notebook's own finder and its list of recent files.

```mermaid
flowchart LR
  K["⌘⌥N, ⌘⌥B, launcher, palette"] --> P["One list: open or make"]
  P --> N["Notes: the Notebook's files and recent files"]
  P --> B["Boards: the Board module's data"]
  P --> O["Open the Notebook: editor tile"]
```

Your own shortcuts stay as you set them. A key you gave to a module's command used to be dropped without a word when attn started using that key itself. Now your key wins, and the attn action shows as Unassigned in the shortcut editor.
