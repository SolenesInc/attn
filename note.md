Agents can now see and drive a view's tile. `attn view shot` saves a PNG of the tile alone on the caller's machine, outposts included. `attn view press` gives the tile keys, a press at a point, or a drag. Both are also offered as tools. The user keeps the keyboard and the pointer. A press cannot start the view's commands, answer a confirmation, type in a field, or send the answers.

The picture is one pixel per point, so a point read off it is the point `view press --at` takes. The Rune pin also fixes a hang: a subtree capture on an idle GPU window never answered, because nothing polled the device.

From an outpost session, a shot, then `view press --from 100,141 --to 580,140` (drags card c-3 from Backlog to Review), then a second shot:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6b4c795e1c22cafeadfaa7c5552088fc8981f6206a1a6b774ca0b449c0fec1b8.png)
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eeda5ecba9ee9e8cb0796163001c441a96270de5aded65e64f27e28702059a7e.png)
