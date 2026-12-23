Notebook pictures, module pictures, chat pictures, Quick Capture's previews and the files that ask command blocks carry now open through `file_open`, like every other file. The old messages (`fs_read_asset`, `module_picture_read`, `ask_command_file_read`) are gone, and `attachment_get` stays only for `attn agent attachment`.

- A picture over about 6 MB now draws, because it no longer has to fit one message.
- A command block's file inside attn's own data folder is no longer carried, because no path opens there. The agent is told so.

![A module's screen drawing a PNG and an SVG](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c6c6e5ecf1fee92dca641a091a93f2a02376b0210a1a1714bf0cb5bfd8aff0b4.png)

![A sent picture in Quick Capture's recent messages](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e77107067114fc781557b85d00ef7a1ff0388bfa526accb654e03258745b8388.png)
