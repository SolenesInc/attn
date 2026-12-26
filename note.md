Two faults in the Rust daemon are gone: a message typed into an agent can no longer press keys, and on Linux the Notebook no longer misses changes when many files change at once.

## A message to an agent stays one message

attn types a message for an agent, such as one from another agent, into the agent's terminal as a bracketed paste. Two marks around the text tell the program that it is pasted, not typed. attn did not look at the text between the marks. So a message that held the end mark ended its own paste, and the agent took the rest as keys.

This message says `review this`, holds the end mark, and goes on with a line break:

```
before   paste starts | review this | paste ends | Enter pressed | rest typed as keys
         the agent got: "review this"

after    paste starts | review this[201~ ⏎ rest | paste ends
         the agent got: the whole message, as one prompt
```

The daemon now drops every control character from the text, except tabs and line breaks. Commands that attn types into a shell already had this rule, and both now use one function. What the user pastes in the app got the same rule in `01f3b9d877`. An ordinary message is typed exactly as before.

## The Notebook on Linux notices that it missed something

Linux keeps a queue of file changes for each program that watches files. When the queue is full (16,384 changes by default), Linux drops the rest and puts one overflow mark in the queue. The daemon ignored that mark. A note that changed at that moment stayed old on screen. A folder made at that moment was never watched, so nothing in it showed up later either.

```mermaid
flowchart LR
  full[Queue full] --> mark[Overflow mark]
  mark -->|before| ignored[Ignored: old notes, unwatched folders]
  mark -->|after| again[Watch every folder again]
  again --> told[Tell the app that the whole folder changed]
```

macOS already worked this way.

## How it was checked

- Each fix has a regression test that fails without it: `a_text_cannot_end_its_own_paste_or_press_a_key` and `a_watch_that_missed_changes_tells_so_and_watches_the_folders_made_meanwhile`. The second one overflows a real queue and runs on Linux only.
- On a running Rust daemon, an agent sent the hostile message took only `review this` before the fix, and the whole message after it.
- Two reviewers read both commits. They found one thing, an import that would have broken the Rust checks on macOS. It is fixed.

The Go daemon, which no build uses any more, keeps both faults until its code is deleted.
