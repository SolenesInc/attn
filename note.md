# A module draws the first two dialogs, and any module can ask a question

The question before a desktop closes, and the one before a module approves a pull request, are now drawn by a module that ships with attn, called **Dialogs**. They look and behave as they did. What is new is that you can change them: edit that module, or pick another module's screen with **Show dialogs with …** in the command palette, and both change at once. **Show attn's own dialogs** brings the built-in look back.

A module can also ask its own question now, where it had to draw a fake dialog inside its tile before:

```lua
if attn.confirm({ title = "Delete board?", text = "Its pages go too.", yes = "Delete", danger = true }) then
    store.remove("board")
end
```

The close question before, drawn by attn's own code:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9aea9487649047a2bc5607793a547c86189b452f077af2b676f83c6fbe854c3e.png)

And now, drawn by the module. Only the panel's rounded edge differs, by a shade too faint to see:

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3df7b14f9a62eca8b362d8ddc719a46903bbb0cad804c8fbe74f0ea4379a5884.png)

Here someone edited the built-in module. The border is blue, and the button says "Never mind":

![edited](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0f6b1263ff268e4f24481ad1cbcafab7d9ee72fc796a5ede57a396ab7b5a57c3.png)

Here they picked another module's screen, which draws the same question its own way:

![another module](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dd1531f73d8ba9b70c2c0785c89d1c9f08e980a4673cb42db69c6dd4412f2246.png)

## Who does what

The module draws only the panel. attn keeps everything that makes a dialog safe to rely on: it dims the window, holds the keyboard inside, cancels on Escape or a press outside, gives the keyboard back, and carries out the answer.

```mermaid
flowchart LR
    A[attn: close a desktop] --> Q[attn: the open dialog, others wait]
    B[a module: attn.confirm] --> Q
    Q -->|title, text, buttons| P{picked screen draws?}
    P -->|yes| M[the module's panel]
    P -->|fails or draws nothing| S[the copy inside attn]
    M -->|dialog.answer or dialog.cancel| Q
    S -->|dialog.answer or dialog.cancel| Q
    Q -->|the answer| A
    Q -->|true or false| B
```

A broken module can never trap you without a dialog. If the picked screen has a mistake in it, raises an error, runs forever or draws nothing, attn draws that same dialog from a copy it carries, and `attn module show` says what went wrong. A screen that runs forever delays each dialog by about 0.1 s, the time limit attn gives it.

Only the screen that draws the open dialog can answer it. So a module that asks a question cannot answer it for you, unless you picked that same module to draw your dialogs. If the module that asked reloads or closes, its question closes too, as a cancel.

## What it costs

Drawing with a module takes 1 to 2 ms longer, and the dialog still shows in the first frame after the press:

| Dialog | Before, median | Now, median | Now, slowest |
|---|---|---|---|
| Close a desktop, first after start | 3.5 ms | 4.7 ms | 6.3 ms |
| Close a desktop, later | 3.1 ms | 4.5 ms | 6.6 ms |
| Approve a pull request, first after start | 3.7 ms | 5.5 ms | 8.3 ms |
| Approve a pull request, later | 2.6 ms | 4.7 ms | 7.5 ms |

Measured in release builds on one machine, from the press to the finished list of things to draw. The graphics card's own work is left out. An open dialog repaints nothing.

attn's other dialogs are still drawn by its own code. They move in later landings, together with text fields in dialogs and answers that can be checked before the dialog closes. On a phone, `attn.confirm` raises an error, because the phone shows no dialogs.
