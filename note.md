# A bot can have skills

A bot can now keep the recipe for a task as a skill, and use it the next time the task comes up. Ask it to save one, write one yourself on the bot's page, or put a folder in the bot's `skills` folder. After a task that it is likely to do again, the bot can offer once to save it.

A skill is a real folder with a `SKILL.md` file: a name, when to use it, and the steps. It can hold other files too, such as a script that a step runs.

The bot page has a new tab, Skills. Steps are written in the same editor as the Notebook, and the Instructions tab uses that editor now as well. Look at the files under the steps: a press opens one in the same tab.

![The Skills tab with one skill open: when to use it, its steps and one file](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dcfe70e250ab5bfc777244fe8ab26fc3b06716acdc57f988880db36d2e982cbf.png)

Each change of a skill puts a card in the bot's chat, whoever made it. The card shows the changed lines of each file, and Revert brings the whole folder back.

![The chat card for a new skill with two files](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c14af5a310113570bfa0c42785419fe8589966178f25612d6c34d2379bab985a.png)

## How it works

The folder is the truth. attn compares it with the last version it kept, saves the difference as a new version, and places one card. It keeps the newest ten versions of each skill.

```mermaid
flowchart LR
  bot[The bot, during a run] --> folder[Skill folder]
  page[The bot page] --> folder
  editor[Any other program] --> folder
  folder --> compare{Differs from the last version?}
  compare -- yes --> version[New version of the whole folder]
  version --> card[Card in the bot's chat]
  card -- Revert --> folder
```

The comparison runs at these times:

- **A run of the bot ends:** all its changes share one card.
- **A change on the page or a Revert:** at once.
- **A change by another program:** once the files have rested for a minute, so typing in an editor does not make a card at each pause.
- **attn starts:** a change made while attn was off gets its card then. Below, a skill was deleted while attn was off, and Revert brought it back.

![A card for the removed skill, and one for the skill that Revert restored](https://land-feed.caketroll.cloud/m/SolenesInc/attn/63a77f976aaf352aa5c34808ce532f6fae57ba99e128a9157380374ad793370d.png)

A new chat of the bot starts with the list of its skills: name, when to use it, and where the file is. The bot opens `SKILL.md` only when it needs that skill. When the list changes, its next message carries the new one.

## Good to know

- A step in a skill counts as your permission for that step. The bot is told to write such a step only when you asked for it.
- When a change makes `SKILL.md` unreadable, the skill leaves the list but its card still has Revert. A new folder that attn cannot read shows only in `attn bot skill ls`, with the reason.
- The phone shows the cards, and the skills in the bot's details, there only to read.
- Bots are still an experimental setting.

Modules get the Notebook's editor as a part of their own screens, `ui.editor`, for markdown and for code.
