Module screens can draw pictures: `ui.image({ src, w, h, alt, ... })` shows a file a module's program wrote into its files folder, read from the home with the new `module_picture_read` request (confined to that folder, pictures only, about 6 MB at most). Everything is behind `modules_enabled`. Glance's Inbox uses it to show Telegram photos in their bubbles; the phone shows `alt`.

The app reads module pictures through the same `Pictures` that markdown, asks and the Notebook use. A picture is read once while a screen draws it. Pictures a still-shown screen drew before stay, up to 64 MiB decoded, the least recently drawn going first, so switching chats and back draws the photos in the first frame without asking the home again. A chat of photos paints nothing while idle, like a chat of chips.

![Glance's Inbox with a wide photo, a tall one and one still downloading](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f59975734d7eb9ea444c317ad07cf558c51f2c0df5bf8d01d7c2e664ec742b80.png)
