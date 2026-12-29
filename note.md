A bot that is busy shows three hopping dots over the corner of its picture. On the smallest picture, 18 px, those dots covered most of the bot's letter. They now have a size of their own there: 2.3 px dots in a pill of 15 × 9 px, which leaves the letter in view.

| Picture | Dots | Pill |
| --- | --- | --- |
| 36 px, a bot's row | 4 px | 27 × 16 px |
| 26 px, the header of its chat | 3 px | 21 × 12 px |
| 18 px | 2.3 px | 15 × 9 px |

A module gets it from `ui.monogram` with `size = "small"` and `busy = true`. No screen of the app draws the small picture with dots yet. The title bar, the overview and the list of agents under Cmd+K do so next, and pictures come with that landing.
