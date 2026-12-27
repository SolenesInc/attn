# Going back in a chat shows one card

When you go back in a desktop chat, the messages that leave now stand in a card as wide as the chat. Before, they were a thin line with a small stack of cards, and the summary sat in a narrow box behind a pen. Two go-backs in a row looked wrong that way.

Going back is still off by default, behind the setting `chat_go_back_enabled`.

Before you send, the card says how many messages will leave and how the first one began. If you asked for a summary, you edit it in the same card. Here Claude Code wrote the summary:

![Before sending](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1b6fdc4a58a43bc2b82807fbddb794fe3786dcd4cb9409df78a4d23536a9930f.png)

After you send, the card says what was set aside, and shows the summary that the agent got. A second go-back at the same place adds a row to the same card instead of a second line:

![Two in a row](https://land-feed.caketroll.cloud/m/SolenesInc/attn/978ffc98978eda9cb86380fcec359ee8dc13bd713abd976b771ef81e3131fbb9.png)

**Read** opens the set-aside messages inside the card, behind a coloured line, and **Hide** closes them. **Bring back** puts them back in the chat:

![Read](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6e0c0d49e9daf4c683b5c43d9b5e61ea9fb5ab0bbf58893c2ec0d641c2ba3919.png)

The first words come from the go-back row that the daemon sends. A go-back made before the daemon sent them shows only the count.

A stand-in for the summary field is also gone. A covered window could keep that field after its go-back was dropped, and the app crashed when the window lost focus. Rune, the UI framework, now builds the view before it asks a field anything, so the field no longer needs one.

For about a tenth of a second while a message is sent, both the old and the new card can show.
