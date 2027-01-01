# Chat failures and stops

Chat failures and stops show why a chat run, a press, or a model or mode pick did not work, let you stop and continue a run, and bring your unread messages back to the message box when they were not read. Both the desktop app and the phone app show the same failures and follow the same rules, with fix controls suited to each screen.

- **People:**
  - **Desktop:** chat tile failure cards, composer bars (out-of-view failure, refused press, late pick failure, limit warning), Stop and Continue controls, Escape, `mod+enter`, the sidebar, and Home's Failed group.
  - **Phone:** chat failure cards, message-box bars (out-of-view failure, refused press, late pick failure), the Stopping line, Stop and Continue controls, and Queue's Your turn section.
  - **Their own shell:** `wsctl` sends `chat_stop`, `chat_continue`, and `chat_dismiss_failure`.
- **Agents:** None.
- **Triggers:** a failed run or failed start, an agent missing its answer deadline, a model, effort, or mode pick failing after acceptance, or a storage error ends the run or records a standing failure. A failed run notifies paired phones ([phones.md](phones.md)).

## Differs

- **Failure wording:** every failure sentence is generic and names no provider, account, or agent. Unknown kinds say "Something went wrong" with the raw error folded behind Details.
- **Failed runs:** a failed run shows a card with no Retry button and no Continue. When the card is out of sight, a bar above the message box shows the failure. Once fixed or dismissed (`×`), the card collapses into a one-line row that opens to the error when details are available. Dismissing a failure sends nothing.
- **Failed presses and late pick failures:** a failed press (send, stop, move to background, continue, compact, go-back, attach, approval, dismiss, an immediate model refusal, or on desktop a rule revoke or an immediate mode refusal) shows a bar above the message box (on phone, a failed rule revoke shows inline under the call). A model, harness, effort, or permission-mode pick that fails after the chat accepts it shows its own bar above the message box, independent of run failures, until dismissed or replaced by a newer pick.
- **Standing failed mark:** a resting chat shows as failed for a run failure until dismissed, another run starts, or a successful `/compact` clears `context_full`. It shows as failed for a pick failure until dismissed with target `"pick"` or replaced by a different newer pick. Local desktop fixes such as signing back in or an expired limit fold the card to a line with `×` without clearing the failed mark.
- **Returned messages:** when a run fails, is stopped, or going back fails, a person's unread messages leave the chat and return to the message box before newly typed text, with their pictures. Messages from bots, agents, and attn stay waiting behind a failure and go out with the next message, Continue, or a successful `/compact`. On failure, a queued `/compact` is dropped with a notice.
- **Stops:** while stopping, the chat shows a ticking Stopping status. A stopped run ends on a line and offers Continue.
- **Desktop:** cards offer concrete fix buttons when one applies (Sign in, Connect, Replace key, Choose another model, Compact, Install). At the newest message, `mod+enter` takes the first fix or Continue. While working, Escape first leaves a branch or closes a limit warning (from the composer), then stops the run when no higher overlay takes Escape. While idle or stopping, Escape dismisses a refused bar, pick-failure bar, limit warning (from the composer), or standing failure card. At a known usage limit, a warning bar holds the message until dismissed or another model is picked. Failed chats appear in the sidebar and in Home's Failed group.
- **Phone:** cards offer Compact when the conversation is too long for the model, Details, and `×`. Sentences for a sign-in or a key say to act on your computer. A limit, an empty account and a model that is not available state only the failure, and the user can pick another model with the button in the message box. Failed chats show the failed mark on their harness logo (or a red dot for bots) and appear under Your turn.
- **Bots:** bot chat start failures and failed routine runs follow their own cards and rows ([bots.md](bots.md)).
- **CLI:** `attn agent list` and `attn agent peek` still print `idle` or `waiting_input` for a failed chat ([agent-state.md](agent-state.md)).
- **Restart and durability:** standing run failures and pick failures survive daemon restarts. An accepted model, effort, harness, or permission-mode pick stays accepted, and any later failure appears as a pick failure. A silent agent is ended as silent. While a harness retries its model on its own, the chat shows a retry notice and keeps the run open.
- **Idle cost:** the stopping timer ticks only while the chat is visible.

## Traps

- Sending a message while a file transfers shows a refused bar over the composer instead of sending.
- Dismissing a failure clears the failed mark and sends no waiting messages.
- Phone emulator checks for stops, Continue, failed starts, and failed runs live in `phones.drive`, which starts the stand-in Attn Cloud and Android emulator.

## By hand

- **Provider and account failures:** use the fake Attnx provider setup in [harnesses.md](harnesses.md) (`sk-refused`, `noCredit`, and the Go usage limit).
- **Late pick failure and failed press:** trigger a refused press and a late model or mode refusal on desktop and phone. Confirm the bar appears above the message box, a pick failure marks the chat failed, and `×` or Escape clears it.
