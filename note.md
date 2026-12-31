# A module's commands work from the command palette

A module can now put its own commands in the command palette, under words that it chooses. Before, a module got one row per screen, "Show … in a tile", and a command could not ask for anything.

![Two commands of a quick notes module in the palette](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d762e6f05d871d91807ce30ea3a351b0d665a04339c2f3b267df29adc1ae1b4b.png)

A command says what it leads to: a program, one of the module's screens, or the data the module keeps. A command that saves to data opens no tile. You type the note in the palette, press Enter, and a notice repeats what was saved.

![The palette asks for a note](https://land-feed.caketroll.cloud/m/SolenesInc/attn/81a0dc529b03842d3934c1e949c42b7e448c875c74a8c5ddb46960ffe2e622a4.png)

![The notice after the note is saved](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3e41d4835561ce11a89ad30aaf5b74d08bb6b145558e192fbf3b0e219aa35c0e.png)

A command can also let you pick one item from a list the module keeps, last used first, with a "new" command at the bottom that takes the words you typed.

![Picking a drawing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b93a595243fdc339c8b60bb1db35e7944cc97e0c8c0f255d3cca08ec4e110e66.png)

```mermaid
flowchart LR
  row[Row in the palette] --> ask{Does it ask?}
  key[Your own shortcut] --> ask
  ask -- yes --> q[Question in the palette]
  ask -- no --> run[Run]
  q -- Enter --> run
  q -- Esc --> back[Back to the commands, or close when a shortcut opened it]
  run --> program[Program runs]
  run --> screen[Screen opens in a tile]
  run --> data[Item is saved, no tile]
```

A module that declares no command for a screen keeps one row for it, now called "Open Pomodoro" with "Module" on the right.

![The row of a module that declares nothing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c036b3332266f59cc72b32e8d1d767b21b5adf7c702b2e8a6b76c6ab4e86e375.png)

A shortcut pressed while a tile is in a window of its own asks its question in the main window, because the palette lives there. A question closes when you switch profiles, so an answer never lands in another profile. A list shows its first 200 matches, and typing finds the rest.

The Board still uses its own special list. It moves to these commands in the next landing.
