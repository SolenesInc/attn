# A module's title bar gives way as the window narrows

When the window gets narrow, attn's title bar drops its parts one at a time so that nothing overlaps. A module can draw its own bar in that place, as the built-in Sessions module does, but such a bar dropped nothing. In a narrow window its parts ran into each other. Now both follow the same order, and the Sessions bar gives up the same things at the same widths as attn's own.

Module screens show only while the experimental `modules_enabled` setting is on, and it is off by default. attn's own bar drops its parts at the widths it did before.

The Sessions bar before and after, at three window widths. Look at the middle row of each: before, the critical notification is cut off and the desktops are out of sight; after, the pill is whole and the desktops are gathered. At 480 the buttons at the two ends fill the bar, so little of the waiting pill fits in either.

![The Sessions module's title bar before and after, at 1200, 720 and 480 wide](https://land-feed.caketroll.cloud/m/SolenesInc/attn/de46895db43ab66069f5dfc725fa8427d6f00e9da8ce34be15f88dea98c632d7.png)

## One order for everything in the bar

Each thing the bar can give up has a number. The bar takes the lowest number first and gives the highest back first when the window widens.

| Number | What goes |
|---|---|
| 10 | the names in the waiting pill |
| 20 | the critical notification |
| 30 | the runs chip, and the desktops gather into one chip |
| 40 | the end of the profile's name |
| 50 | the desktop chips |
| 60 | the shelf |
| 70 | the word in the waiting pill, which leaves its number |

A module that uses attn's waiting pill, notification, runs chip or desktop chips gets those steps without asking. For parts of its own it calls `attn.giveWay` with its numbers, and the call returns the step the bar has reached. Its steps mix with attn's: a module's 15 comes after the pill's names and before the notification.

```mermaid
flowchart LR
  A[The window narrows] --> B{Do the parts overlap?}
  B -- no --> C[Draw]
  B -- yes --> D[Take the next number, for attn's parts and the module's]
  D --> E{Is the room it frees known?}
  E -- yes --> B
  E -- no --> F[Lay it out and measure] --> B
```

A step can name the parts it hides. attn then knows how much room that frees and can take several steps before it draws, so a sudden resize of the Sessions bar shows its final form in the first frame.

The steps stay until the bar is wide enough again. They also start over when a screen says that what it holds has changed, such as another agent waiting. A step that a screen takes does not count as such a change. Otherwise the bar would give way, grow back and give way again on every frame.
