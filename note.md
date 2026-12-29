# Open a bot's details and its workers on the phone

A press on the "i" at the top of a bot's chat on the phone now opens the bot's details: every tab that the page has on the computer, only to read. Before, the phone had no way to see a bot's instructions, routines or workers.

- **It opens where you need it.** While one of the bot's workers is busy it opens on **Workers**, otherwise on **Profile**.
- **A worker opens.** A press on a worker opens its terminal or chat, and Back returns to the list. A press on a worker that waits for an answer goes to the question's card in the bot's chat instead, and one whose agent is closed opens its seed, which holds the result. A press on such a worker in the bot's chat, or on a mention of it in a text, does the same; it said "This session is gone."
- **Nothing there changes the bot.** The buttons and fields that change something are not drawn. A command that would change something is refused with a reason.
- **The model shows.** Profile names the bot's model and effort in the same words as the computer, also when somebody picks another while the page is open.
- **A routine's question names the routine**, above the question's title on its card and before the bot's name in the Queue.

![The Profile tab on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4d49aad7d55be9bec9f1d0f8d42aa82202977d088e471562f613eea2a1c5a6fa.png)
![The Routines tab on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f3b70f99892abd61f89dcfa9166f113574d2ce372c4ce68d5a6678df032a35e4.png)
![A routine's question in the Queue](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7ff042249ce4d4d93a5d38627c9c9f5c1353c2ec775c9e7042b77e9fb055d4f6.png)
![A question's card, lit after a press](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9dc12a20b98480fa2fa8c12f2647773f9b591ae3f343e5cbf3b9b2f9bd81bc44.png)

## How a press travels

```mermaid
flowchart TD
  I["i in the bot's chat"] --> D["Details: the module's own page,<br/>attn.viewOnly() is true"]
  D --> T[A tab, search, scroll] --> D
  D --> W{Press on a worker}
  W -->|it waits for an answer| C["Its card in the bot's chat"]
  W -->|otherwise| S["Its terminal or chat, Back returns"]
  D --> X[A command that changes something] --> N[Refused on the phone]
```

The page is the one the computer draws, `internal/modules/builtin/bots/page.luau`. A module's screen asks `attn.viewOnly()` and leaves out what changes something; the phone refuses such a command anyway.

## What the home sends

Home Gateway api 53 only adds fields:

| Field | Says |
|---|---|
| `for_bots` | The sessions that work for a bot, apart from the others, so that no list shows them |
| `worker_of` | The bot of such a session |
| `workers` in `sessions_closed_result` | The seed of each closed session that a bot started |
| `routine` on an ask | The name of the routine whose run asks |

A phone before 53 gets none of these. A home before 53 offers no "i".

The page also reads `model`, `effort` and `label` of the bot's chat, which modules on the computer already have. The home reads them only for the bot that a phone shows.

## Checked

The wire tests cover old and new phones and homes, the tab that finds a worker that finished weeks ago, and a page that changes nothing. Every tab was looked at on Android, dark and light. The pictures from an iPhone follow with the next step.
