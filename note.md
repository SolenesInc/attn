Diagrams in a markdown reading now take the room of their block instead of a fixed 680 pt. On a wide document tile, a left-to-right flowchart stays left to right across the column, a diagram in a list runs to the column's end like tables and pictures, and Focus diagram opens the diagram as its card lays it out. Rune 0bc32b4c5 computes each diagram's room (a table's room, capped by `diagram_max_width`); `attn_ui::system::laid_out` lifts the cap once a reading knows its column, and readings without a measured column, such as log entries, keep 680. A resize relays a diagram out at each new width, which the plan's probe measured at 8 ms at most for real diagrams.

Before (2560×1440):

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1da439dc6e1fadb4b8c2dd06d5fd7f1d032787e41c7fb6c4de96b74b66ba1e99.png)

After:

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3c0b091a4c51aade8d017a7abcd5c62c9d4c8947c629ddcb9c8a8cfeadeccea2.png)

![focus after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/abd9b9a8530f75f90444c4c707ed0f0e835ad3f0d31bfb0e4e4fa0ad0c916b95.png)
