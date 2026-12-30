# The Board opens in the phone app

You can now open a board on an iPad or iPhone and write on it by hand. The
**Notebook** tab has a button, **Open the Board**, while the Board's experimental
switch is on. It shows the same boards and pages as the Mac, with the same tools
sized for fingers. The switch is still off by default.

![A full page on an iPad, with the pen picked](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1d2fde99f41e71a4ae5e93d687e944f059d669c6f9115b3b92b6e6941ceee393.png)

![The same page on an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bb62bff228991598a520fb3c1ff2623e706a07c74047d15df42546432026e98a.png)

Until you tap the pen, a touch moves the page or picks an item, so you don't draw
by accident. Two fingers move and zoom. When an Apple Pencil writes, the hand that
rests on the screen is ignored: attn drops wide contacts, and anything that lands
while the pen is down or just after it lifts.

A new board is one tap away: **New board** sits beside the open board's name, and
the first screen offers it when there is no board yet.

![Naming a new board on an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c5bbb315f2914989ffdeb5002374855dc22a86e05c83335e92a1aaa0990ecbfe.png)

![The first screen when there is no board](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bf1f16934e16b31805e2d1096f0ddba8db4203337dd761ff157b407d95cd6b30.png)

When you type low on the page, the page moves up so the words stay above the
keyboard.

![Typing above the keyboard on an iPad](https://land-feed.caketroll.cloud/m/SolenesInc/attn/82c2c6c8b4dec0b4f4ee7f3b5f47da8eee947e5097cf5adbf470dfde247413b3.png)

## How a big board stays quick

A board with ten full pages is several megabytes, but you look at one page. The
computer now tells the phone which pages exist, and sends a page only once the
screen shows it. Until it arrives the Board says "Loading the page…" and takes no
ink.

```mermaid
sequenceDiagram
    participant P as Phone
    participant H as Computer
    P->>H: show the Board
    H->>P: names of all pages, no contents
    P->>H: the screen reads page 2
    H->>P: page 2
    P->>H: each stroke, as it is drawn
    H->>P: page 2's later changes only
```

Opening a ten-page board sent 148 KB in 76 ms on a local network stand-in, and a
dense page about 450 KB. Other modules can use the same: `read.loaded` tells a
script whether something has arrived, and `ui.touch` gives it each finger and pen.
Phones with an older app get everything at once, as before.

## Limits

- A stroke drawn while the computer is out of reach stays on the screen and is
  sent later, also after you leave the app and come back. Going back to the
  Notebook drops it.
- Tried in iPad and iPhone simulators. A real Apple Pencil was not tried yet.
- On Android the Rust library builds, but the app was neither compiled nor tried.
- You cannot send a page to an agent from the phone yet. That comes next.
