# Boards are in the phone's Notebook, and New opens an empty one

The Notebook tab of the phone app now lists the boards, the last used first, and has one **New** button. New opens an empty board of paper pages at once, with the pen picked, and asks nothing. Before, the tab had one link, which opened the last board.

The three boards used last show first, and the rest are one tap away, so that notes stay close:

![The Notebook tab on an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ae1f10add3e19e9b5dc36216c6c7cd96fd0db20c68cfe38e56d64607553d0cce.png)

A board made with New is named after the day and time, and can be renamed. It takes ink and text at once:

![A new board on an iPad with a text and a line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4c8d441b891db1e91bbe56716af20b2cd83d380e350c26760b2ec2222ce2d0a1.png)

While you write a text low on the page, the page moves up so that the keyboard does not cover it:

![Writing low on the page on an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/53e21dd637ba7a87a95214512dec0c8f5446f3df98f85f25cb64cc72b537fc51.png)

**A board that nobody wrote on leaves nothing behind.** Until the first stroke or text, the board is only on the phone. The first thing you put on it saves the board and then itself:

```mermaid
sequenceDiagram
  actor You
  participant Phone as Board on the phone
  participant Home as attn on the computer
  You->>Phone: New
  Note over Phone: An empty board, only here
  You->>Phone: the first stroke
  Phone->>Home: the board
  Phone->>Home: the stroke
  Home-->>You: the board is in every list
```

**Every new board now gets an id that is never used again**, on the Mac too. The id used to come from the name alone. So two boards of one name, made on two devices in the same minute, would have been one board.

The app and the computer update separately. With an older attn on the computer, New works too, but saves the board at once and opens it as open space. Strokes that have not reached the computer are still lost when you leave the Board without a connection, which is the next change.
