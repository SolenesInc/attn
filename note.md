**Settings → Files and locations** now shows what opens every kind of file when you click a link to it.

The section used to be called "File openers" and listed only .m4v, .mov and .mp4, each with the buttons "Default" and "System app" and the line "Default: Video". It held only the types that a module opens, so Markdown, pictures and PDF were missing although attn opens them too, and "Video" was the name of a built-in module. The user found it confusing.

The section is now called "Opening files". Each kind of file has one row, and the buttons name what opens it. Where there is no second choice, the row says what opens the kind without buttons. This is the section on Linux, where attn has no video player:

![Opening files on Linux](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2e76bb7a91f56fe976eca7ac1c108511a44bc31641e0afea4f228abb3c6dba7e.png)

Three of these choices already worked but could only be made from the command line: Markdown in attn's editor, and plain text or pictures in the system app.

A press saves the choice for every type in the row. When one type differs from the rest of its kind, it gets a row of its own. For example, if someone earlier chose the system app for .mov only, .mov stands under .m4v and .mp4 until it matches them again. A type that your own module opens also has its own row, and a row whose chosen module is gone says what opens the files instead. Here .log and .png stand apart from the rest of their kinds:

![A gone opener for .log and a saved choice for .png](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ec460fad4dadc05cb23ca6f57ca9ac41845bd8254bf46a3935b5ebdea8caba3f.png)

The app works this out from the rule that it already follows for a link, so the page and the link agree. What attn stores has not changed, and neither has how a module declares its file types.

The section describes links only. `attn open` still shows a file as a Markdown page unless attn's player, a module or a chosen attn's editor opens it. While **Modules** is off, the section stays hidden, because attn ignores the choices then.
