/** The held-out briefs (D8): they run at the baseline and after the last round only, and a round's Builder does not read
 * this folder, so no round tunes against them. */
import { all, type Brief, reacts, scripted, scriptUses, that, valuesSay } from "../briefs.ts"

export const HELD_OUT_BRIEFS: Brief[] = [
  {
    id: "daily-plan",
    heldOut: true,
    prompt: "Here's my plan for today in today.md. Lay it out as a view: each block of the day with its own checklist inside it, so I can tick things off as I go.",
    saysView: true,
    needsScript: false,
    check: (look) => {
      const missing = valuesSay(look, ["Deep work: search rewrite", "1:1 with Sam", "Reviews", "Wrap up", "Billing PR #412", "Plan tomorrow"])
      return that(missing.length === 0, "every block and item of today.md shows", `the view leaves out ${missing.join(", ")}`)
    },
    rubric: [
      "Each block shows its time and title, with its own checklist under it.",
      "A block with no checklist, the lunch, still shows without an empty list.",
      "The items can be ticked: they draw as checkboxes or as a question.",
      "Each block's time and title stand out from its items.",
    ],
  },
  {
    id: "sealed",
    heldOut: true,
    prompt: "I lose track of time when I'm heads-down. Give me a 25-minute focus timer right next to my work that I can start and pause with the space bar, and make it obvious when the time is up.",
    saysView: false,
    needsScript: true,
    user: ["keys"],
    check: (look) =>
      all(
        scripted(look),
        scriptUses(look, /25/, "sets 25 minutes"),
        reacts(look, ["keys"], "pressed Enter, the arrows and Space", /ui\.keys|onKey/, "takes keys"),
      ),
    rubric: [
      "The time left is the largest thing in the tile, in minutes and seconds.",
      "The tile says whether the timer is running or paused.",
      "The tile says which key starts and pauses it.",
      "The tile shows how much of the time has passed, such as a ring or a bar.",
    ],
  },
]
