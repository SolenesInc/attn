Opening a board on your phone without a connection no longer leads to a false warning.

Opening a board saves the time it was last used. The phone treated that time like something you drew: with no connection it kept the time, and compared it with the computer's later. If you had also opened the board on the computer, the two times differed, and the phone said:

> **Changed meanwhile.** One thing you changed on the Board was also changed on the computer, and stayed as it is there.

If the board had been deleted, it said that something you drew was not saved. In both cases you had drawn nothing.

The phone now keeps only what you draw or write, and the pages and boards that this is on. The time a board was last used goes straight to the computer, and is dropped when there is no connection.

```mermaid
flowchart LR
  A[Board on the phone] -->|strokes, texts, pages| B[Kept on the phone until the computer has them]
  B --> C[Computer]
  A -->|when it was last used| C
```

The cost is small: a board that you open without a connection does not count as used just then, so lists that put the board used last first do not move it up.
