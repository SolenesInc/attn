A program in an attn terminal now gets exactly one answer to each question it asks the terminal, in the order it asked. That holds whether or not the terminal is on screen.

## What went wrong

Programs ask the terminal things: where is the cursor, which kind of terminal are you, what is the background colour. The terminal types the answer back, and the program reads it like keys. A missing answer can leave a program waiting. An extra one can show up as stray text.

Two parts of attn answered:

- The PTY host, the process that runs the terminals, scanned the output for a few known questions. It threw away its own terminal's answers that ended in `R` or `c`, because the scan was meant to give those. The scan did not know them all.
- The app answered the rest, but only for a terminal it was showing.

Here a program asks six questions in one go, on a terminal that is on screen. The cursor is at row 1, column 3:

| The program asks | It read before | It reads now |
|---|---|---|
| Where is the cursor? | nothing | `1;3` |
| Which terminal are you? (DA2) | the app's answer, nothing when hidden | one answer |
| Where is the cursor? (extended) | nothing | `1;3` |
| Are you all right? | the answer, twice | one answer |
| Where is the cursor? | `3;1`, a later position | `1;3` |
| What can you do? (DA1) | one answer | one answer |

## How it works now

The host's own terminal is Ghostty. It knows every question, so it answers them all while it reads the output. The scan is gone. The app still sends its answers, because a host lives as long as its terminals and older ones still need them. The daemon marks them, and a new host drops what is marked.

```mermaid
sequenceDiagram
  participant P as Program
  participant H as PTY host
  participant D as Daemon
  participant A as App
  P->>H: Which terminal are you?
  H->>P: The answer
  H->>D: The output, with the question in it
  D->>A: The same output
  A->>D: The app's answer
  D->>H: The app's answer, marked
  Note over H: A new host drops it. An older host types it, as before.
```

Terminals that are open when you update keep their old host, so they behave as before. New terminals and reloaded agents get the fix.

A program that sets its own colours is now told those colours when it asks. Before, it was told the theme's.

## Less work for the same output

Reading 8 MiB of output costs the host much less without the scan. Median CPU time of 9 runs on Linux:

| Terminal | Before | After |
|---|---|---|
| Hidden | 290 ms | 50 ms |
| On screen | 330 ms | 100 ms |

## If attn goes back to the Go daemon

The Go daemon does not mark the app's answers. On a terminal whose host started since this change, a program that asks DA2 while it is on screen then reads the answer twice, and `>1;0;0c` can show up as typed text. Reload the agent or close the terminal to end it.
