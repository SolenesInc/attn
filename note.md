A module screen now draws again when a value its `render` read changes, as the module guide promised: a change at, under or above a path the last render read redraws the screen, and nothing else does. Before, only changes to a screen's kept lists redrew it, so Glance's Mac card, mail, calendar and Telegram state stayed stale until a chat changed or a key was pressed. Behind `modules_enabled`.

Glance with stand-in sources after 62 s idle, before (the CPU history holds one sample) and after (it grew every 10 s). Frames drawn in the last 60 s: 9 before, 10 after.

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2fa02150254ae56b35637f48f568750f9cf1ebc35ec9aaec32eff3c61c982355.png)
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b941fc1b599bdd2d153ad2ee0c4c363c37356a0f7a99fdb03023921843f1836c.png)
