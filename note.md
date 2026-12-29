While a chat runs on your phone, heading-only reasoning summaries now fold into a single tappable thought line under "Working" instead of stacking dozens of bare "Thought" rows. Prose thoughts stay inline with a plain-text preview, and shell commands that include an agent description show that description and open to the raw command on tap.

GPT-6 models emit short bold headings as their reasoning summary, and long turns previously stacked every heading as an identical collapsed "Thought" row on the phone. Meanwhile, `execute` calls with an agent-provided summary still printed the raw command inline and ignored the summary.

The phone classifies each reasoning entry in Markdown as either a heading-only thought (headings or bold-only paragraphs, closing an unclosed trailing bold delimiter while streaming so live chunks do not flash out of the fold, while preserving 4-space or tab-indented code blocks as prose) or a prose thought. The flow for live rows in `foldedRunItems` and `Rows.ts` splits by kind:

```mermaid
flowchart LR
  R["Live reasoning row"] -->|"Heading-only"| W["Folded thought line under Working"]
  W -->|"Tap line"| S["Inline collapsed thoughts"]
  R -->|"Prose thought"| P["Inline thought with plain-text preview"]
  P -->|"Clears stale heading preview, keeps count"| W
  C["Execute call with summary"] -->|"Non-waiting"| CS["Summary text, tap opens raw command"]
  C -->|"Waiting for OK"| H["Approval card keeps raw command"]
```

When a prose thought arrives after folded heading-only thoughts, the folded thought line clears the older heading preview so it does not show stale text above visible prose, while keeping the thought count and tap-to-expand action. Collapsed reasoning rows now show the plain text of their first block (with ` …` when more blocks follow), falling back to "Thinking…" or "Thought" only when empty.

For non-waiting `execute` calls on non-server tools, a non-redundant summary renders in proportional text without the verb and marks the row expandable so tapping reveals the full command (even for short one-line commands where `call.command` is omitted on the wire) alongside any output. Waiting approval cards (`Held`) and the permission panel keep displaying the raw shell command—falling back to the first non-empty command line if a script starts with a blank line—never the agent's summary.

Phone retains its native inline working line rather than porting desktop's docked live card; live calls and assistant commentary stay inline under "Working". Rendered phone screenshots could not be captured on this Linux host (`lynx` has no Android emulator or iOS simulator installed); visual verification relies on the `Chat.play` suite and review against the Option C phone reference views.
