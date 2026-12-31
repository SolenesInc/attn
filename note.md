# The Board is opened and made in the command palette

The Board had a list of its own inside the New agent dialog, and code all over the app that knew about it. It now offers its two commands the way any module can, and the special code is gone.

![Open a board and New board in the palette](https://land-feed.caketroll.cloud/m/SolenesInc/attn/59b7834dbbb3bb54019f92aeb7efe5c386d858641adb941141359b104d0f6bb7.png)

Cmd+Option+B, or Ctrl+Shift+B on Linux, still lists your boards. The list now opens in the palette, with the board you used last on top and **New board** at the bottom, which takes the name you typed. The clip goes through it all with the keyboard alone, also with the Board in a window of its own.

![The Board from the keyboard](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7510e742cefd8d005e20efb5b90b42e852339b4bf4739eeeb1b3e06fdd8f3a7e.webm)

The **Board** row in the New agent dialog leads to the same question that **New board** asks. The boards in the Notebook work as before.

![New board asks for a name](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8efcf8df8a973fcecb1441a523e2ec7913a0c0dc65af1bb012511c09da838deb.png)

```mermaid
flowchart LR
  key[Default key] --> open[Open a board]
  row[Palette rows] --> open
  row --> new[New board]
  dialog[Board row in New agent] --> new
  notebook[Boards in the Notebook] --> open
  notebook --> new
  open --> tile[The Board's tile]
  new --> tile
```

A module command can now have a default key. A shortcut that you set wins over it, and you can unbind it or reset it like any other. If you had changed the keys of the old Board commands, set them again on the new ones.

Boards you have not opened since this change stand below the others, by name, until you open them once.

Phones that people already have keep working and keep their order. The Board still writes the time a board was opened where they read it, and still understands how they ask for a board.

Two changes help every module: its commands appear in the order it declares them, and typing its name finds them before **Reload** or **Update**.
