# A chat can take its files back with it

Going back in a chat now can return the folder's files too. Until now, going back to an earlier message removed the agent's words but left its edits, so the agent read a chat in which it had never touched files that were already changed.

This is the daemon's half. Nothing in the app asks for it yet: the desktop and phone controls come next, and all of it waits behind `chat_go_back_enabled`, which is off.

## What happens

Before each of your messages, attn saves a copy of the checkout inside its git repository, where neither branches nor the log show it. Going back with the files picks the copy of that message.

```mermaid
sequenceDiagram
    participant You
    participant attn
    participant Folder
    participant Agent
    You->>attn: a message
    attn->>Folder: save a copy
    attn->>Agent: the message
    Agent->>Folder: edits files
    You->>attn: go back to that message, with the files
    attn->>Folder: save what is there now
    attn->>Folder: return the copy
    attn->>Agent: your new message, and which files went back
    You->>attn: Bring back
    attn->>Folder: swap the two again
```

A real run with Claude Code: the agent added a line to `notes.txt`, renamed `app.py` to `main.py`, made `docs/readme.md` and overwrote the ignored `build/out`. Asked first, attn answered that 4 files would change. After going back, `git status` was clean again and `build/out` still held the agent's version. Bring back returned all four changes.

## What stays

- Commits, branches, what you staged, a merge in progress, submodules and ignored files are never touched.
- Your own edits since that message go back too, because attn cannot tell them from the agent's. Bring back returns them.
- A new file over 16 MiB is not copied, and stays as it is.

## When it is refused

Two agents in one checkout would undo each other's work. So files go back only while the chat is the only agent there, on any profile, and attn checks again right before it moves anything. A plain terminal does not count.

When git fails halfway, on a full disk for example, attn puts back what it had moved and returns your message. If it cannot put a file back, it names the file and where git keeps it. After a crash in the middle, the next start finishes the job and leaves alone what you changed since.

## Cost

| Repository | Files | Per message, median | Added to `.git` by 100 messages | After git packs them |
|---|---|---|---|---|
| attn | 11,670 | 94 ms | 9.2 MiB | 0.3 MiB |
| t3code | 35,030 | 207 ms | 10.9 MiB | 0.5 MiB |

Measured on a busy Linux desktop with a debug build, four edited files per message. The copies go when the chat closes. Reviews save the checkout with the same code, and it now reads a checkout with an old git index once instead of twice: 354 ms instead of 1,131 on attn.
