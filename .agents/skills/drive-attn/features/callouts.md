# Callouts

Callouts let an agent point at a part of the app window with short text, like a guided tour. An agent uses a callout when the user asks where something is, or when the agent wants the user to go to another agent. A ring highlights the part the agent points at, and a card appears beside that part. The user steps through the card, and the last step can take the user to an agent or a desktop. Callouts are always on.

- **People:**
  - The card names the agent showing the callout and the step number. Its first button reads "Next" on earlier steps, "Done" on the last step, or "Go there" when the last step names an agent or a desktop. Its other button ends the callout.
  - Enter and → do what the first button does, and Escape ends the callout, but only while the card has keyboard focus. The first button then shows "↵".
  - Pressing `session.details` gives keyboard focus to the card, and pressing `session.details` again gives focus back.
  - In their own shell, people run `attn callout show --session <id>` to show a callout in the name of that session.
- **Agents:** agents run `attn callout anchors` to list the parts a callout can point at, and `attn callout show` to show a callout. The tools `callout_anchors` and `callout_show` do the same. A crew member's name works in place of an agent's. `attn skill --reference callouts` teaches agents when to point. The chief's onboarding gives its tour of the app with callouts ([crew.md](crew.md)).

## Differs

- **What the agent learns:** `attn callout show` returns when the app has accepted the callout. attn never tells the agent whether the user finished, ended, or missed the callout.
- **Off-screen anchors:** if a fixed anchor is not on screen, attn refuses the whole callout. If an agent or a desktop is not on screen, attn still shows the callout: that step places the card in the middle of the window and says that the agent or desktop is not on screen. "Go there" still works.
- **Order of steps:** "Go there" appears only on the last step. On an earlier step that names an agent or a desktop, pressing Enter moves to the next step.
- **Keyboard:** when a callout opens, the card takes keyboard focus if nothing else holds it, as on Home, or if a web page holds it. A terminal or a text field keeps keyboard focus. While a text field has focus, `session.details` does nothing, so the user must click the card instead. When the callout ends, typing returns to the terminal that had keyboard focus.
- **One step or several:** clicking outside the card or opening another dialog ends a one-step callout. A multi-step callout does not end on a click elsewhere, so the user can try what the callout points at. While a dialog such as the palette is open, a multi-step callout hides and returns on the same step afterward.
- **Flow:** `queue` is on screen only in attention queue flow. In attention queue flow, a step pointing at an agent that waits for nothing opens the sidebar's agent list to show that agent.
- **Sidebar and views:** when the sidebar is collapsed, `sidebar` and `desktops` point at the rail or the attention queue bar, and `home` is not on screen on the attention queue bar. `settings-button` is on screen only on Home.
- **Profiles:** a callout needs an app showing the profile of the agent that sends the callout, and can name only agents and desktops in that profile. Switching to another profile ends the callout.
- **Several apps:** when more than one app shows the profile, attn sends the callout to the app that connected last. A phone never shows a callout.
- **Restart:** a callout ends when the app quits, and attn does not tell the agent.
- **Browser and asks:** the page in a browser tile and the page in the Asks panel hide while a callout card is showing, and return once the card is gone ([browser.md](browser.md)).
- **Idle cost:** an open callout card draws nothing new until something changes.

## Traps

- While a dialog such as Settings, the palette, or What's new is open, attn refuses every callout with `on screen now: none`. The refusal also lists `agent` or `desktop` as not on screen when the callout uses them, even though those anchors work once the dialog is closed.
- `--session` takes a session id, not a session name.
- A callout card on `commands` covers the top of the sidebar, so pressing a row there, such as `sidebar.overview`, lands on the card instead.
- `callout.ring` does not appear in `bridge tree`, so compare the box of `callout` with the box of the anchored part, or take a screenshot instead.
- Known fault: attn never treats `crew` as on screen, even though the sidebar shows the crew, so attn always refuses a callout that names `crew`.
- Known fault: in attention queue flow and on the rail, a step pointing at a desktop says that the desktop isn't on screen even though the desktop's chip is showing. "Go there" still works.
- Known fault: the fullscreen garden does not block a callout pointing at an agent or a desktop. The callout's ring then appears over the garden, where none of the sidebar is showing.

## By hand

- **The ring:** show a callout on `garden` and take a `bridge shot`. The ring surrounds the garden button in the title bar, and the card appears under that button.
- **A finished automation run:** in the desktop sidebar or in attention queue flow, finish an automation run, fold the finished runs, and show a callout pointing at that run's agent. The finished runs open, and the card stands beside that agent's row. This check needs an automation that has run ([automations.md](automations.md)).
