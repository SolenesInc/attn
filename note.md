Nothing works differently in the app. When you press a seed or session ID, attn opens what it did before: the running agent, a closed agent's card, or the seed.

The code that recognises those IDs used to live inside the terminal, and Markdown borrowed it from there. It now has its own module, `references`, that both use. This prepares for copying IDs from every place attn shows them: desktop fields come next and will use the same module instead of adding a second lookup.

```mermaid
flowchart LR
  T[Terminal: cells, marks, daemon requests] --> R[references: ID scanner, what the profile knows, link addresses, route]
  M[Markdown: bots, waiting presses, deleted worker check] --> R
  F[Desktop fields, next] -.-> R
```

Take a press on `ag-7yd2rk` in a document. `references` answers with one of four routes: open it now, ask the daemon first, check whether a closed worker's conversation still exists, or say attn cannot find it. Markdown then acts on that route, because only Markdown knows whether the press came from an ask, where a seed opens beside the question instead of as a tile.

The terminal still opens a closed worker's card directly, without that conversation check, as it did before.
