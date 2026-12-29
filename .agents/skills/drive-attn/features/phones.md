# Phones

A paired phone shows the bots, crew, agents, asks, Garden, and Notebook of one profile, and rings when an agent needs the user. On the phone, the user can answer asks, type to agents, approve calls, move seeds, and comment on notes. The home and the phone both connect to a relay in Attn Cloud, so neither needs an open port, and the relay forwards only what the two encrypt for each other. Phone access is experimental and off until the user turns it on. [The phone app](../../../../docs/guide/reference/phone-app.md) tells users how each screen of the app works, and this card does not repeat it.

- **People:**
  - "Phone access" (`phone_access_enabled`) is in **Settings → Experimental** and at the top of **Settings → Phones**. **Settings → Phones** shows whether the home is connected to Attn Cloud, and the last error when it is not.
  - **Settings → Phones** pairs a phone with the profile on screen and lists the phones paired with that profile. Each phone has its own level of notifications, "Pause", and "Revoke".
  - Under the phones, the user picks which agents of the profile notify its phones. The section also holds "Hold notifications while I'm at the computer" (`phone_hold_at_computer`, on by default).
  - "Phone notifications…" in the menu of an agent's sidebar row sets the bell of that one agent for all phones. The item shows once the profile has a paired phone or the agent has a bell.
  - The phone app has four tabs: Queue, Garden, Notebook, and Pairings. Pairings scans a pairing code or takes its text, and holds the same notification settings as the computer.
  - On iOS, the share sheet of other apps sends a file or a text to an agent.
  - **Their own shell:** `attn session bell` sets an agent's bell, and `attn settings set phone_push.roles crew,builder` picks who notifies.
- **Agents:** an agent cannot pair a phone or send to one directly. The user's phone rings for `attn ask` and `attn tell` ([asks.md](asks.md)). `attn turn open` makes the phone ring when the agent stops. A run that attn starts to deliver messages ends its text by telling the agent that the phone stays silent when it stops, unless the agent runs `attn turn open` first.
- **Triggers:** the events in the next section notify the phones without anyone invoking them.

## What rings the phone

- **Events that ring:** a new ask, a new message from `attn tell`, a call that waits for approval, a run that failed, and an agent that stops and waits for the user. An answer after which the agent waits for nothing does not ring, and neither does a stop that one of attn's own messages caused. Both ring if the agent opened its turn with `attn turn open`.
- **Which phones ring:** attn applies the first of these rules that decides for a phone. A paused phone never rings. The agent's bell for this phone comes next, and then the agent's bell for all phones. Then the roles of the profile decide, although "Always notify asks" lets asks through from a role that is off. The phone's own level comes last.
- **Levels:** "Attention" lets through asks, approvals, failed runs, and turns that an agent opened. It holds back an ordinary stop.
- **At the computer:** attn holds a notification while the user is active at a computer that runs attn. It sends the notification when the user locks the screen or gives no input for `activity.presence_idle_seconds` (90 by default), if the user is still needed by then. Held notifications survive a restart of the daemon, and turning phone access off drops them.
- **When the reason is gone:** attn takes a notification off the phone once the user answered the ask, sent the agent on, or settled the turn. If the home cannot reach Attn Cloud, attn drops a notification that is more than two minutes old.
- **Answering from the notification:** the user can answer an ask from its notification only when the ask is one question with words or with up to three short choices, and nothing else. An amendment takes back such a notification and does not ring again. A message from `attn tell` can be dismissed from its notification when the notification shows the whole text. A call too long to show can only be refused from there.

## Asks on the phone

- The phone lists open asks and those answered in the last day, also the asks of a snoozed agent, which do not ring.
- When an ask is only one question with one choice to pick, a tap on the choice sends the answer at once. To send words along, the user writes the note first.
- The user can pick, write an answer of their own, enter a number, and add a note. The phone cannot attach a file or add a condition to a choice, and sends the user to the computer for a question that wants a file. The phone shows files and conditions that were sent from the computer.
- What the user began to answer stays on the phone while the app runs, and does not show on the computer.
- "Run" on a command opens the terminal of that command over the whole screen.
- An ask too large for one message shows its size and must be answered on the computer.
- When no agent will get an answer, the ask says so, and the user can send the answer to the Chief if the profile has one. An ask with more than one recommendation offers "Accept all recommended".

## Differs

- **Profiles:** a phone pairs with each profile by its own code, and the app merges all pairings into one Queue. Deleting a profile disconnects its phones.
- **Bots:** a bot's question is a card in the bot's chat, and the ask's row and notification open the chat at that card.
- **Crew:** the user can start a crew member that is between sessions from the phone, but cannot close one.
- **Chats and terminals:** an unsent message to a chat is one message on the phone and the computer. An unsent message to a terminal stays on the phone.
- **Offline:** when the home is away, the phone keeps its lists, marks them offline, and turns buttons that need the home off. A comment on a note waits on the phone and goes out once the home is back. "Forget" then warns that notifications keep arriving until the user revokes the phone on the computer.
- **Restart:** pairings survive a restart of the daemon and of the app. A pairing code on screen does not.
- **Outposts:** phones reach an outpost's agents through the home, and only the home connects to Attn Cloud. **Settings → Phones** on an outpost says so.
- **Versions:** a home refuses a phone app that is much older and asks the user to update it. A newer phone app hides what an older home cannot do.
- **Terminal size:** a phone that shows a terminal takes part in deciding its size, as [terminals.md](terminals.md) describes.
- **Wide windows:** in a window at least 700 points wide, such as an iPad's, the list stays at the left and what it opens stands beside it.
- **Android and iOS:** only iOS has the share sheet. "Refuse" on a notification takes the reason on Android, and refuses at once on iOS.
- **Idle cost:** with phone access off, the daemon holds no connection to Attn Cloud. With it on and no phone connected, the home sends one ping every 15 seconds.

