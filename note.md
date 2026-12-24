When a message on the phone names a seed, an agent or a bot, the phone now shows what state that thing is in, and a tap opens it. Before, the name was a blue link that did nothing when you tapped it.

A small mark stands before the underlined words. A seed shows its own drawing, in the colour of its state. A live agent or a bot shows the same state dot as the queue. A closed agent shows a hollow ring. An ordinary web link stays blue.

The picture shows the look that was chosen on the left, then the built app on an iPhone Simulator and on an Android emulator. All names are invented.

![The chosen look, the iPhone and the Android phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/38c66857bba74d4ca48be7c37dac36400325b2eece90aaaad186ea93e8a37354.png)

A tap stays inside the app: a seed opens its screen, an agent opens its session and a bot opens its chat.

![A tapped seed, agent and bot on the iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a97e060dd816910f078895cc5cdc062585684021f51c8b6a302db13f6c265321.png)

In a chat, a seed id or a full session id written as a bare word gets its mark too. Asks, files and seed documents draw their links the same way. Notifications stay plain words.

## Where the state comes from

The phone already holds the open part of the garden and the live sessions, so most marks need no request and change as the work changes. For the rest, such as a closed agent, the phone asks the home once for all the missing ids together.

```mermaid
flowchart LR
  message[Message names a thing] --> own{Does the phone hold it?}
  own -->|yes| mark[Mark, words and a tap]
  own -->|no| ask[Ask the home once]
  ask -->|found| mark
  ask -->|not found| plain[Plain words, no tap]
```

## Limits

- A thing the home does not know, or a live session that the home does not list to phones, is plain words.
- A closed agent opens the session screen, which says that the session is gone.
- With a home that is older than this phone build, names look as they did before.
