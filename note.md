# An agent's picture of a tile no longer moves the chat you are reading

Since attn moved to the new version of Rune last night, a chat jumped to its end whenever an agent took a picture of any tile in the same window, with `attn tile shot` or `attn surface shot`. If you had scrolled back to read something, you lost your place. The picture of a chat you had scrolled back showed its end too.

The chat now stays where you left it, as it did before. No installed attn has this fault.

The cause was one call. To draw a tile at rest, attn asks Rune to finish everything that moves. In the new Rune that call also takes chats back to their end, and a second one leaves them alone. attn now uses the second. A new test scrolls a chat back, takes its picture, and checks that the same message is still in the same place.
