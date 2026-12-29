# Bots have a place of their own on the phone

Your bots now stand at the top of the phone's Queue, by name, and in no other list of agents. A row shows what the bot said last, how long ago, and what goes on:

- three hopping dots while the bot itself works
- a glow in the picture's colour while a worker or a routine runs for it
- the number of messages you have not read, or a pink "?" while a question waits

The approved page is at the left of each pair, the phone (Android) at the right, dark and then light. The orange line on the phone is there because this emulator cannot receive notifications.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/172eff6ac9a2759941180860706632a3c27f7a416e6f9b6117c0d134895ad840.png)

## A question is answered where it was asked

A bot's question used to open a screen of its own. A press on it, on its notification, or on the "?" at the top of the chat now opens the bot's chat at the question's card, and the card's border lights up for a moment. One press on a choice answers. "Other…" opens a field for your own words and a note.

The clip starts in the Queue. Watch the border, and then the dots on the bot's picture once the answer has gone to its worker.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0e8571a682d2765ab4f8a2c5888ee97923a1c0c9779f9393dff842b831449010.mp4)

What a bot only tells you, without a question, has no card in the chat, so it keeps its own page.

## You see that the bot is still at it

A bot often sends a first line and works on. Three large dots stay below its words until it is done with your message. They do not show in a turn that attn started by itself, because such a turn may end without a word, nor while the bot waits for your OK.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1a478527870ad74b514a101ef50ec022e8d506ae96f2a0fce53a6c52bbf6370e.png)

## Reading on the phone counts

A bot's chat that is open on the phone now counts as seen, so its number goes on the phone and on the computer. The app closes its connection when it leaves the screen, so a phone in your pocket does not count. Regular agents and crew members do not change.

## How the phone learns this

```mermaid
flowchart LR
  subgraph Home
    B[Bots] --> L[List of sessions]
    W[Workers and routines] -->|how many work now| L
    A[Asks] -->|names the bot| K[List of asks]
    G[Garden] --> S[garden_search]
  end
  L --> Q[Queue and the top of a chat]
  K --> Q
  K --> C[Card in the bot's chat]
  S -->|read.seeds| M[A module's screen on the phone]
```

The home counts what runs for a bot in one function, `running_for_bots`, so that the computer can show the same number. The connection between phone and home (Home Gateway) goes to api 52. An older phone app gets nothing new and works as before. With an older home, the new app shows the bot's agent instead of its last words, without a glow.

A screen that a module draws on the phone can now search the garden with `read.seeds`. The next step needs it: the bot's details, whose Workers tab finds workers that finished weeks ago.

## What it costs

The phone's native side moves the dots and the glow. On an Android emulator, over 10 seconds:

| Queue on screen | Frames drawn | JavaScript threads |
|---|---|---|
| one bot busy, with a worker | 89 | idle |
| no bot busy | 0 | idle |

Still to come: the "i" with the bot's details, the new line of workers in the chat, and pictures from an iPhone.
