Pictures in document tiles, seeds and asks are now decoded for the column of the readings that show them, not the widest reading anywhere in the window. Opening a wide ask no longer sends every tile and seed picture to be read again. When reading a shown picture again fails, the picture stays as it was, and the missing-image placeholder shows only when a first read fails (bug 2571f8c).

A document tile at 2560×1440 after its column grew and the sharper read failed. Before:

![before: placeholder](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ded44028c159064865ae65f91dd14fc2b9f4a434833de34ca29c1ca483350523.png)

After:

![after: the picture stays](https://land-feed.caketroll.cloud/m/SolenesInc/attn/586b3be0521f74d4aa612b48c5ece6f9ba4d8c71d811d616502b11820b2e7cbf.png)
