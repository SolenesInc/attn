# Animated pictures play again, and two more things the Rune switch broke

attn moved to a new version of Rune, the toolkit that draws its window, a few hours ago. Three things stopped working in that move. No installed attn has them. All three work again.

**Animated pictures.** A GIF, WebP or APNG in a document stood still on its first frame. It plays again.

**Large drawings in a module's screen.** Rune draws an SVG at most 4,096 pixels tall or wide. When a module's screen showed a larger one, attn took it for a blurred photo, asked for the file again, and never stopped. attn now remembers how wide it asked for a picture, and asks again only when the screen needs it wider.

**Pictures of tiles.** When an agent runs `attn surface shot`, the graphics card hands the picture back only to a window that is drawing. With attn's window idle, the agent waited for the window's next frame:

| `attn surface shot sessions/home`, window idle, on a Mac | Time |
|---|---|
| Before the move | 0.15 to 0.19 s |
| After the move | 2.18 s |
| Now | 0.16 to 0.20 s |

The window now keeps drawing until the picture has arrived, and then rests again. attn's test windows hand their pictures over in the same way now, so the tests that take pictures fail if this breaks again.
