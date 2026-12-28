attn no longer keeps a copy of Rune with changes of its own. Rune is the UI library that draws the app. attn now builds on Rune exactly as its authors publish it, one fixed version at a time. Nothing in the app looks or works differently: the last sync had already emptied the copy, and this change takes away what was left around it.

```mermaid
flowchart LR
  subgraph before["Before"]
    U1["Rune, from its authors"] -->|merged every week| F["attn's own copy, with its tests"] --> A1["attn"]
    F -->|patched Luau| A1
  end
  subgraph after["Now"]
    U2["Rune, from its authors"] -->|one version, unchanged| A2["attn"]
    L["patched Luau, in attn's repository"] --> A2
  end
```

One thing in the copy was never about Rune. Tiles can run small scripts in a language called Luau, and attn stops a script that runs too long. Luau itself cannot be stopped in the middle of one long built-in call, such as sorting a million numbers, so attn builds it with a small patch that makes those calls stoppable. That patched library now lives in attn's own repository, beside the code that needs it, with a script that makes it again from the published version.

Moving to a newer Rune gets simpler. The weekly job used to merge, run the copy's tests on two systems and keep a list of tests that fail upstream. Now it picks the newest version, changes attn where Rune changed, compares screenshots, measures the app and lands.

attn can still take a fix early. A branch in our GitHub copy of Rune holds the one fix until Rune's authors have it, and then attn goes back to the plain version. The old branches stay there, because released versions of attn build from them.
