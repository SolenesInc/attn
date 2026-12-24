A markdown tile, a review, a surface or the Asks panel now opens and saves a file only for the profile it is shown in. Before, some of these requests left the profile out, and attn then served them with no check. A tile in one profile could show, and overwrite, a note in another profile's Notebook, or show a file from attn's own data folder. The same held on an outpost.

When a profile may not read a file, the tile says why. Here "launch-plan.md" was open in the Default profile, and its folder then became another profile's Notebook. The tile on the right shows the reason in place of the text, and it closes like any other. The document beside it is in no Notebook and works as before.

![A saved tile says its file is in another profile's Notebook](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6ba9b75f2cb2ff2905caa4bfe94d838f322d581c4fb6abcbf8d55fbc527ee838.png)

The request's profile used to do two jobs: it said whose file this is, and it marked a request from an editor tile. Leaving it out to mean "not an editor tile" also skipped the check. The two are separate now, and the machine that holds the file refuses a request that names no profile.

```mermaid
flowchart LR
  A[Tile, review, surface or Asks panel] -->|file and profile| B[Machine that holds the file]
  B --> C{May this profile open it?}
  C -->|yes| D[Text]
  C -->|no, or no profile named| E[A sentence saying why]
```

Some files in attn's data folder are still a profile's own, and they still open there: files brought from another machine, its Notebook, its modules' source, its crew members' homes, and the checkouts where its automations review pull requests. Only the attn app may ask for a document's text this way.
