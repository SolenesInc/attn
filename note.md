# Pasted text can no longer press keys in a terminal

Text you paste into a terminal in attn now stays a paste, whatever is hidden in it.

Shells and agents ask the terminal to mark a paste: one short sequence before it, one after. Text between the marks waits for you to press Enter. A web page can hide the closing sequence inside text that you copy. attn sent such text as it was, so the paste ended at the hidden sequence and the shell took the rest as typing. A line break in the rest was an Enter, and a command ran that you never confirmed.

Both pictures show the same clipboard pasted into zsh: `echo hello`, the hidden closing sequence, then `touch PWNED` on its own line.

Before, both commands ran as soon as the text was pasted:

![Before: zsh ran echo hello and touch PWNED](https://land-feed.caketroll.cloud/m/SolenesInc/attn/63b0c3e78a4c6753abb4513c6ec59694ce894053547d3cb0d1b462c84f9fd84c.png)

Now the text waits at the prompt, highlighted as one paste, and nothing has run:

![After: the whole text waits at the prompt](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5b5adbed91df343bcb383ca9903f87450ed9b7d4edd9d90f69682f34476d67c9.png)

## How it works

The app removes every control character from a paste except tabs and line breaks. Control characters are the invisible ones that act as keys, such as Escape, Ctrl+C and Delete. Without its Escape character, the closing sequence is plain text: that is the `[201~` in the second picture.

```mermaid
flowchart LR
    paste[Clipboard text] --> drop
    files[Paths of dropped files] --> drop
    reply[Reply typed on a hidden agent's card] --> strip
    subgraph app [attn app]
        drop[Remove control characters] --> mark[Add the paste marks if the program asked for them]
        strip[Remove control characters]
    end
    mark --> term[Shell or agent]
    strip --> term
```

The rule also holds when the program did not ask for paste marks. An ordinary paste reaches the terminal exactly as before.

## What this does not cover

Messages that attn itself types into an agent, such as one sent from another agent, go through the daemon and still lack this rule. That fix is separate and comes after the daemon's move to Rust.
