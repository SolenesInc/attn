# A live view keeps its last values when you come back to it

A view that runs a command drew empty for a moment each time you came back to its desktop, and after a daemon restart, until the command finished again. The view's machine now keeps each command's last output on disk and the tile shows it at once, then the command runs again as before.

The values stay until the view's file or its command is removed, so a view that was closed and opened again also starts from its last values.

![The view 455 ms after coming back to its desktop, showing the run from before it left](https://land-feed.caketroll.cloud/m/SolenesInc/attn/550798981176d019cc41177ed3784f9ade721cdac59be591157c8f7482859229.png)
