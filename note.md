Agents in an attn chat can now place a **chat card**: a module screen drawn among the chat's messages. A module declares a screen with `place = "chat"`; the agent runs `attn chat place <module>/<screen> --text <line> [--subject '{"seed":"s-…"}']` or the tool `chat_place`. Behind `modules_enabled` and `chat_agents_enabled`.

- A card placed during a run is drawn below that run's answer; one placed while the chat is idle leaves it idle.
- The transcript, the catch-up on a harness switch, and the app (until the subject has arrived, with modules off, or with the module gone) show the card's text line.
- Each card in view runs its own script, and a card scrolled away drops it. Measured on an M5: under 0.02 ms of module code per frame at 200 and 1,000 entries, and no frames while idle with a card in view.

![A chat card under the last answer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/03a2ff8db4887ac372db6f4f3a0b4a1d07e773db66453000591e6955625457ac.png)
