The phone's Queue now marks each row with its delegation role (or the crew sun), using the Mac app's icons. Sessions with no role stay unmarked.

The home sends the role from Home Gateway api 22, so icons appear once both the home and the phone app are updated. The icons are committed PNGs drawn from the Mac's SVGs (`pnpm run role-icons`, Mac only); a drift test fails when the Mac's icons change.

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bae983b58f777250f148a3f4da76d810821b46016f3d9f44ac663aeb98ddf36b.png)
![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/24d5cc19280f27d70d9c6f6fe2d51abeb69ed478ba019bf43d2af4a64dabb8ba.png)
![all roles, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/92ef0298ef7ad6143a38da4f6c22cffd4e0bb81ef3cad15646bf462caa03604f.png)
![all roles, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8a93abb94ac3ce401b8cd7ea10bc5f36b2c752f202ba05501c85aaffe4676411.png)
