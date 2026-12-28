**attn stands in the iPhone's and iPad's share sheet.** From Photos, Files, Safari or any other app: Share, attn, pick an agent, add a note, Send. It takes pictures, PDFs, text, links and other files, up to 50 MB each and 20 at once.

- The agent gets a Quick Capture with a command that saves each file on its own machine, also on an outpost. A crew member between sessions wakes up for it.
- When the computer is away, the sheet says that nothing was sent and offers Try again. It keeps no queue, so nothing goes out later unseen.
- Home Gateway api 51 carries it (`share_file`, `share_send`, `share_discard`), so the Mac needs this build too.
- The sheet is its own app extension. Reverting the second commit alone takes it out.

![Photos with a note, on an iPad](https://land-feed.caketroll.cloud/m/SolenesInc/attn/627a41373af934eb51639d329177e7873e7aaeaecdd053f6d586ad0e41ee101e.png)
![A Safari page, on an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0eb372d6557a5b7b890d275bc131fb11f093ec56aa4bd6118094fd8f0ed33a0e.png)
![A file over the limit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8bc2b0783c3e2a22f6d4ca0f257c77119efd032a19bd48a33c62344818c2b7ac.png)
