The home now sends a phone a Home Gateway message of any size. A message larger than one Cloud Relay frame goes as part frames (`0x05 | last | bytes`), and the phone joins them before it decodes. Only a phone that announces api 29 gets part frames.

So modules reach the phone whole, with every script. The home no longer drops a module or an `attn_data` value larger than a frame and logs a line. A phone build older than api 29 gets no modules and says "This home shows no module screen." The Cloud Relay and its contract do not change: a part frame is the opaque payload of a `data` frame.

![m-module-screen](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4c145d4be1b5d936ab51078d9847f04cb19ca097f44d780be617693db30b0721.png)

![m-row-opened](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8a7feac128f6ae18126dc10f36891602270630840a89a35dadbb7bcdf4d625e3.png)
