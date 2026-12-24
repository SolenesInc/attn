Typing a path into another profile's Notebook, in the file opener or the New Agent picker, now says that it belongs to another profile and shows nothing of it. A folder around that Notebook leaves it out. The same holds on an outpost.

On a Mac, whose disk accepts a name in any letter case, asking for `KEPT` when the Notebook is `kept` no longer gets past the check, for any file command.

```mermaid
flowchart LR
  A["Typed path<br/>file opener, New Agent picker"] --> B["browse_directory, inspect_path"]
  B -->|"home adds the asking profile"| C{"Same folder as another<br/>profile's Notebook,<br/>or inside it?"}
  C -->|yes| D["Refused, with a sentence"]
  C -->|no| E["Listed, without any such<br/>Notebook under it"]
```

| | Before | Now |
|---|---|---|
| Typed path in another profile's Notebook | its folders and files | the refusal, and Enter in the picker starts nothing |
| A folder around it | lists the Notebook | leaves it out |
| `KEPT` for `kept` on a Mac | read, saved and listed | refused |
| A folder that does not exist | "That folder could not be listed.", or "Directory not found" in the picker | the same |

The file opener on a typed path in the Notebook, and on the folder around it:

![The file opener refuses the typed path](https://land-feed.caketroll.cloud/m/SolenesInc/attn/243981d41a837a9b3e09a20cb0112d769987402284394a6b7801e3f9a1080fb2.png)
![The folder around it leaves the Notebook out](https://land-feed.caketroll.cloud/m/SolenesInc/attn/95eb3a1e8db7c4748908e110da5c6a4aab8a31a734d90bb535331ab68692a6f6.png)

The New Agent picker on the same path:

![The New Agent picker refuses the typed path](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2eac216cd0f1fc2427b518f518c4c909dc15477d354f208dd3b0d6f54f922440.png)

Cost, range of medians over four alternating runs with 24,000 files:

| | Before | After |
|---|---|---|
| Index, plain folder | 27.1 to 41.1 ms | 28.8 to 30.6 ms |
| Index, git repository | 49.6 to 59.8 ms | 48.7 to 51.8 ms |
| Whether 1,000 paths exist | 19.3 to 25.9 ms | 22.5 to 24.5 ms |

A chat in its own window could also wait forever for an answer that came back at once, because the answer went to the main window. The app sent a request before it noted which window asked, and now notes it first. A test on main failed from this in 28 of 100 runs, and now fails in 0 of 300.

A recent folder in the picker is not checked. The letter-case test runs only where the disk ignores case, so Linux CI skips it; it was run on a Mac.
