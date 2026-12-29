Tapping an `attn://artifact/<id>` or `attn://artifact/<id>#<state>` link inside a phone chat now opens the artifact fullscreen on the phone instead of handing the link to the operating system. Tapping Done returns to the same chat, and non-artifact links keep opening as before.

The home's artifact endpoint already serves artifacts by artifact ID and profile without needing an ask. Only the phone route and viewer screen required an ask ID. Moving the ask ID from the path to an optional search parameter lets both asks and chats share one viewer while keeping ask-only features isolated.

Both entry points open the same artifact screen, with ask features active only when an ask ID is present:

```mermaid
flowchart LR
  Ask[Ask screen] -->|"openArtifact(pairingId, askId, artifactId, state)"| Route["/artifact/:pairingId/:artifactId?askId&state"]
  Chat[Chat screen] -->|"openArtifact(pairingId, artifactId, state)"| Route
  Route --> Viewer[Artifact screen]
  Viewer -->|askId present| WithAsk["Loads artifact, tracks viewed version, accepts proposals, shows Answer sheet"]
  Viewer -->|askId absent| ChatOnly["Loads artifact, keeps state, keys, and comments; refuses window.attn.answer"]
```

When opened from a chat, the artifact screen loads the artifact, applies any `#<state>` fragment across initial loads and version updates, keeps the key bar and element comments working, and hides the Answer button and answer sheet. If the page calls `window.attn.answer(...)`, the screen answers with the existing `"this page was not opened from an ask"` refusal. Ask-opened artifacts, including ask cards inside bot chats, continue to pass their ask ID and keep viewed-version tracking and proposed answers unchanged.
