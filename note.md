# Browser commands reach the window that shows their profile

With one attn window on profile Work and a newer one on profile Side, an agent in Work could not use its browser: every `attn browser` command went to the newest window, and that window answered that the tile is not loaded. The command now goes to the window that shows Work.

```mermaid
flowchart LR
  A["attn browser snapshot<br/>from an agent in Work"] --> D{daemon}
  D -->|"a window shows Work"| W["newest window on Work"]
  D -->|"none does"| N["newest window of all"]
```

The second arrow stays because the app keeps a page that an agent uses loaded when its window goes on to another profile. The agent can go on in that page while you look at something else.

A picture of a browser tile with `attn tile shot` takes the same way.

A browser command that you run outside a session with `--profile Side` used to open its page in the profile you used last. It now opens it in Side. Without `--profile` it still takes the profile you used last.
