Pictures in a document on another machine now draw at any size up to 256 MiB. They used to stop at 6 MiB, because the whole picture crossed in one message.

The app sends `file_open` with a file's address, gets a ticket, and reads `GET /file/<ticket>`, which streams the bytes and answers `Range`. Ask pictures, document pictures and pictures on session surfaces use it, from the home and from an outpost. Notebook, seed, module and chat pictures still use their own messages and move over later (`s-y34daf`).

```
app -> file_open(address) -> home -> ticket
app -> GET /file/<ticket> -> home -> outpost that holds the file
```

One thing stops working: a picture in a document whose path leads into attn's own data folder no longer draws.

A 13.4 MB picture on an outpost, drawn by the app on the home and by the app on that outpost (rendered offscreen, before the final rebase):

![The app on the home](https://land-feed.caketroll.cloud/m/SolenesInc/attn/23e81afb38c939e8729c61ef4339081b24fdb41a4707a871b032c8b544523094.png)
![The app on the outpost](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a1ad10e9c50cefee6e189c76b15757c6520f9873029cafe17d679fe4a788a94e.png)
