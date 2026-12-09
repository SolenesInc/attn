Unifies collaborative markdown editing behind daemon-side `docBacking` so Notebook notes, local repository files, and outpost files share the exact same Solo-by-default editor and opt-in **+ Collab** workflow without the native app branching on file location.

- Replaces `attn notebook edit` with four invite-gated stateless catalog tools (`doc_edit` with optional `note` and `mode: "suggest"`, `doc_comment`, `doc_reply`, and `doc_threads`), refusing uninvited or cross-profile callers with `not_collaborator` while preserving the CLI's JSON document-store subcommands.
- Adds daemon-owned, anchored two-way discussion threads (never written into `.md` files) and a steady 300 pt right margin rail during active Collab, keeping user draft comments and thread replies private (`pending: true`) until flushed with **Send N** or per-reply **Send**.
- Trade-off: documents now open in Solo mode (hash-CAS saves with universal inline `Refine` and batched annotations) rather than attaching home Notebook `.md` files to `liveDoc` automatically, keeping idle storage simpler and making agent collaboration explicit per file.

![Solo floating selection toolbar beside selection under wide table](https://land-feed.caketroll.cloud/m/SolenesInc/attn/48fab0765595f7718c5ea15fc1bc1a3e85022f7d219d456eef5263829334006a.png)
![Solo inline comment popover anchored directly beside selection](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3a4d3e852859483a6cb2efe068efe08abdfe7324048e5b3663996fe2f6f2d2fc.png)
![Inline WYSIWYG grid table editor at full table width](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9564303d3fb5f58d628b8f2a9c5fcb0233f91d95ac52f0ac4394be460650cf9d.png)
![Collab setup popover listing same-profile session and edit policy](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b531c1894911980a9386f9c71d33b8c36ab9deb36a7788121371e771dc4e8565.png)
![Active Collab steady right margin rail with suggestion rationale, question thread, queued drafts, and Send 2](https://land-feed.caketroll.cloud/m/SolenesInc/attn/60aae2bbfecfb736cea790c13f485043a99e5abdc4a1e9b0904e833c04cd6e1b.png)
