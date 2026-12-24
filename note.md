attn's Go version of the Agent SDK now copies a session's subagents to a fork as the SDK does when a folder is missing, closed or a link. Nobody sees a change in attn yet: no chat uses this copy so far. A later fork of a chat can.

A session keeps the transcripts of its subagents in a folder beside its own transcript. When a session is forked, the subagents it still needs are copied to a folder beside the fork. A review of main found three mistakes in attn's version of that copy.

| Situation | Before | Now, as in the SDK |
| --- | --- | --- |
| The fork has no folder for subagents, which is the normal case | nothing made the folder, so a caller that only writes files lost every subagent | the copy makes it, readable by its owner alone |
| The session's subagents cannot be listed | they were left out without a word, or a warning blamed one file | one warning says that they cannot be listed, and nothing is copied |
| A symbolic link stands in for the session's folder, its subagents or the fork | it was followed, so transcripts from outside the session could be copied | it is not followed |

The first mistake had been hidden by our own comparison. The two programs that run the SDK and attn's version side by side both made the folder before the copy ran, so both looked right. They no longer do. Each case now also records which folders the copy made, and with which permissions.

```mermaid
flowchart LR
  C[A made-up session] --> S[The SDK's copy]
  C --> A[attn's copy]
  S --> D{Same files, folders, times and warnings?}
  A --> D
```

There are 32 new cases for this copy. An independent reader then tried 116 more and found three smaller differences, which are fixed here too: a stray file named for a subagent, a link that points to itself, and a file where the project folder should be.

The count of past use behind `/stats` also changes in one detail: a transcript line whose time has an impossible offset, such as `+24:00`, no longer counts, because the SDK skips it.

A few differences stay, on input that neither Claude Code nor attn makes, such as a subagent id that is a number. The page on transcripts in the SDK contract docs lists them.
