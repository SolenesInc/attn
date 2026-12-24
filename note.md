# A hidden module screen can no longer move your window

Agents can press buttons in a module's screen while that screen is out of your sight, for example behind an agent you have maximized. Until now such a press could open Settings over what you were reading, take you to another agent, or open a link. Now it can change things in attn, but it leaves your window alone.

What a press does now depends on what its button asks for:

```mermaid
flowchart TD
    P[An agent presses a button in a module's screen] --> S{Do you see the screen?}
    S -- yes --> A[Works as before]
    S -- no --> K{What does the button ask for?}
    K -- "open or move something,<br/>such as Settings, an agent or a link" --> R[Refused. The screen is told why]
    K -- "change something in attn,<br/>such as rename, settle or snooze" --> C[The change is made. The window stays]
    K -- "make something, then open it,<br/>such as starting a crew member" --> M[It is made. Nothing opens]
```

A hidden screen gets one answer for everything refused, so its author can tell the agent what to do. These are six buttons pressed while the screen was hidden:

![The hidden screen after six presses](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6e7e69db6454eff9d10f5ee98eac449c145659175a796949a12bfdcfae22449b.png)

## Two cases where the window still moved

**Starting a crew member.** The app opened nothing, but the home itself switched the window to the new member. The app can now ask the home to start someone without showing them.

Before: you were reading Builder, a hidden screen started scout, and you ended up on scout's desktop.

![Before: the window jumped to scout](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dc4c27776578b0fc71285cbfa68c99205ab51dbfcb5e692051dc82adc05c7a5e.png)

After: the member runs, shown in the sidebar's crew row, and you are still on Builder.

![After: the window stays on Builder](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8064517a0531e2db88753cf486cedbd1937cf455246b1b16d7cf6fff986186e6.png)

**Ending the turn of the agent you are reading.** With the attention queue on, settling an agent takes you to the next one that waits. A hidden press that settles, snoozes or asks an agent to wait no longer does that. If you settle or snooze the agent yourself, the window moves on as it always did.

## What stays the same

Screens you can see behave as before, and so do confirmations. A press in a screen on another desktop was already refused before it reached the screen, and still is. Every command that a screen can run must now say whether it changes attn or moves the window. The build fails for a new one that does not, so the question cannot be forgotten.

Modules are still behind the `modules_enabled` setting.
