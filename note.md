# Stop a background program from the list above the message box

A program that an Attnx agent runs in the background has a Stop button at the end of its line in the chat. That line can be out of reach: scrolled far up, or not loaded at all in a long chat. The card above the message box lists everything that runs in the background, and now each program there has its own Stop.

Look at the last line of the card: the small square beside "Watch the build and its tests". The red Stop under the message box still ends the whole turn.

![A program in the background list, with its own Stop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c80e42fd2631c4f23d3fba5c4fbc98d92d5bf30dc08088ecbb71523c63c55da5.png)

If the program ended just before the press, the app shows the reason that the home machine gives, as it does for the button in the chat.

![A stop that came too late](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2589a2efebecc5d310758e73c14099a37b267b5fbc2b2a72813df6be01fadf8a.png)

## How it works

The home machine now says, for each background task, what a person can do with it. The app draws a button for each entry and does not guess from the kind of task. Only Attnx programs offer Stop today, so a Claude Code chat's background commands show no button.

The two Stop buttons of one program act as one: after a press on either, both wait until the home machine answers.

Tab reaches the button and Space presses it. A screen reader hears which program it stops.

The user guide has a new section on programs: "When an Attnx agent runs a program".
