You can now read your Notebook on your phone. The phone app has a **Notebook** tab with the ten notes that changed last, your folders, and a search by name.

The tab with made-up notes, and a search with the keyboard open:

![The Notebook tab](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4b855edefa301671f6fa5203c60a7d5518f39ae964dc74a4511bd47da6869dc4.png)
![A search for garden](https://land-feed.caketroll.cloud/m/SolenesInc/attn/01edc2377dad016498dc2985e10f62e20a023ca9aaebba075d8445ce586aa9b1.png)

Tap a note to read it as formatted text, with tables, code and diagrams. A link to another note opens on the phone, and **Back** returns through the notes you came from. The same note in light, and in dark with a very large font:

![A note](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d7a4e275b97dfd2879d634cad7ad9be3a03467bba1b4b477a233d41f54fd4ad4.png)
![The note in dark with a very large font](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4347307b4ebd3e7921163810ada931baa31b085c696588783828c60e4b2624e1.png)

The computer decides what the phone may see, not the phone:

```mermaid
flowchart LR
  P[Phone] -- "a folder, some words, or a note and its link" --> G[Your computer]
  G --> C{Inside this profile's<br/>Notebook, and not hidden?}
  C -- yes --> A[List or file]
  C -- no --> R[Refused]
  A --> P
```

It follows symbolic links and `..` before it checks, so a link in a note cannot lead out of the Notebook or into another profile's.

Search looks at names, titles and folders, not at the text inside notes. The phone can only read. A picture inside a note shows as a link that you tap. A link to a heading in the same note does not scroll there yet.

Both sides need this version. A phone paired with an older attn says that the computer needs an update, and an older phone app keeps working as before.
