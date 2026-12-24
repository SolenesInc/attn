A profile's Notebook is now closed to every other profile in the editor tile, the files pane, the note finder and the file opener's search. Before, those could read, change, list and search another profile's notes if they were pointed at its folder, at a folder around it, or at a link to it.

Pointed at the folder itself, the app says why it shows nothing. Look at the line under the search field, first in the file opener, then in the note finder:

![The file opener says the folder is in another profile's Notebook](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c34aa302341b0c087f999484c6d85764e98929c663ffb5665f819027e541ae68.png)

![The note finder says the same](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9af663f142e7eadc5bedbb6cdca25cfea5e8c223d1ceb87fddfe7045c8f73557.png)

The files pane says it too, where the list of files would be:

![The files pane shows the refusal](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4af0d4b8c0b15ca845425e851f4561c01626c09c8324d497411dd90bc2c308ea.png)

Pointed at a folder around it, the app shows everything else. This folder also holds a `kept` folder, which is another profile's Notebook, and neither `kept` nor its notes appear:

![A folder around the Notebook lists only its own files](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e0014a65dbbf4b906c7f17ae32e6db4f157de845bfee4d22b1ed257ac4863152.png)

The app asks the daemon, the background process that owns attn's files, for each file and folder. The daemon knows which folders are Notebooks and whose they are, so it decides:

```mermaid
flowchart LR
    app["Editor tile, files pane,<br/>finder, file opener"] -->|"folder + path + shown profile"| check{"Does it resolve into<br/>another profile's Notebook?"}
    check -->|no| disk["Read, save, list, search, watch"]
    check -->|"yes, asked for it"| refuse["A sentence that does not<br/>name the other profile"]
    check -->|"yes, found on the way"| skip["Left out of the list,<br/>the search and the changes"]
```

Links are followed before the question is asked, so a link into the Notebook is refused like the folder. A question that only asks whether a file exists gets "no".

A tile can already be open on a folder when another profile makes that folder its Notebook. The daemon asks again at every change, so the tile stops hearing changes at that moment, and hears them again if the other profile moves its Notebook away.

Your own Notebook, a folder two profiles share as their Notebook, and ordinary folders work as before.

Searching costs a little more in a git checkout, because the daemon now checks each folder for a link into another Notebook. Measured over 24,000 files, 40 runs each, on a quiet machine:

| Search of 24,000 files | Before (median) | After (median) |
| --- | --- | --- |
| Folder that is not a git checkout | 28.3 ms | 29.5 ms |
| Git checkout | 48.6 ms | 58.1 ms |

Typing a path in the file opener goes another way and still lists names in another profile's Notebook. That is the next change.
