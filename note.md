attn keeps a product map: one page per feature that tells an agent every way into the feature, how it differs by platform or setting, and its traps. Until lately each page was a long list of steps to try by hand, and nobody could tell which steps were still true.

Seven more features now have the new form: asks, the garden, crew, markdown documents, terminals, delegation and automations. Each has a short card to read and a file of checks that run. One command drives the real app and the real command line on a throwaway copy of attn, and says what holds:

```
$ drive crew
crew
  ✓ Only a letter closes a member's session: closing it as an agent or as a tile is refused, and asking it to close asks for the letter
  ✓ A member stays in session when its conversation is cleared
  …
```

The seven files hold 208 checks. With this landing, 39 of attn's 45 features have the new form. Browser, modules, phones, bots, outposts and worktrees are left.

```mermaid
flowchart LR
  card["Card<br/>ways in, differences, traps"] --> agent["Agent that changes attn"]
  checks["Checks<br/>one sentence each, runnable"] --> run["drive"]
  run --> copy["Throwaway attn<br/>with a pretend agent"]
  copy --> result["Passes, or shows<br/>what it saw instead"]
  result --> agent
```

Running the checks against today's attn also corrected the text. The guide page on crew said nothing about what a reload does to a member with no saved model: it moves the member to the current default. The page now says so.

A run also cleans up better. It closes the garden seeds that it planted, so the next feature's checks on the same copy start from a list without leftovers. Seeds that were open before the run stay as they were.

What a check cannot do is still listed in the card under "By hand", such as a real drag between apps or a sign-in with a real account. The checks ran on Linux. They are written to run on a Mac too, but nobody has run these seven there yet.
