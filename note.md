# Find a conversation in Sessions by what was said in it

The filter in Sessions now also searches what you and your agents said, when the experimental setting `conversation_search_enabled` is on. Type a few words and the conversations that contain them show up below the sessions found by name. The one you choose shows beside the list, whole, with the words marked. Before this, the app could only filter by name, folder and repository, and the words could only be searched from a terminal.

The setting stays off by default. While it is off, Sessions works as it did.

In the clip, typing "why did we choose sqlite" finds four conversations. Enter goes to the next match, and after the last one to the next conversation:

![Typing in Sessions finds conversations, and Enter walks their matches](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5f04776806618d28ea02f7618b3424711020f2664b3cb9e0940e24e2078d7fc4.gif)

Reading never wakes an agent. What you see comes from the messages that attn saved, so a closed conversation stays closed until you press Ctrl+Enter (⌘ Enter on a Mac) to resume it. For a live one, the same key goes to the agent.

## How a search runs

```mermaid
sequenceDiagram
    participant You
    participant App
    participant Home as attn on the home
    You->>App: type words
    Note over App: names filter at once
    Note over App: 120 ms after the last key
    App->>Home: conversation_search, with the filters
    Home-->>App: conversations, each with its best message
    App->>Home: conversation_read, for the chosen one
    Home-->>App: the whole conversation with its matches
    You->>App: Enter
    Note over App: next match, without a request
```

Live, Closed, the repository, the folder and the dates narrow the search in the store, before it cuts the list to 60. If the app narrowed the answer itself, it could say "nothing" while a match stood at place 61. An answer to older words is dropped, and old results stay, faded, until the new ones arrive.

On a copy of real data with 43,000 messages, results show 142 to 177 ms after the last key. 120 ms of that is the pause. Nothing repaints once they stand.

## Forget

The ··· menu of a found conversation has "Forget…", which asks first. It deletes the saved messages, and attn's copy of the conversation if there is one. When an open seed still needs that copy, the copy stays, and the screen says so.

## Where it differs from the prototype

The layout and the keys are those of the prototype that the plan chose. The rows, the messages and the colors are the app's own. First the prototype, then the app, with the same invented conversations:

![The prototype with a match in view](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0e2c58ab0af813a5b7a853540403af8034bed32675408449bfd7b86edbf32d4f.png)

![The app with a match in view](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a592386a89a47ac00803264370b7833cae3ed7dfd54a289a87c6a39f3203776f.png)

⌘K gets the same search next, from the same code.

The live check "Enter on a live row goes to its agent" also works again. It waited for a shell started outside the app to come on screen, which attn never promised, and now it opens that shell first.
