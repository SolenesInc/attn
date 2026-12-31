# Phones

Phone access lets the user pair a phone with one profile to see its bots, crew, agents, asks, Garden, and Notebook, and get notified when an agent needs the user. On the phone, the user can answer asks, type to agents, approve calls, move seeds, comment on notes, and mark up a plan. Both the home and the phone connect to a Cloud Relay in Attn Cloud, so neither needs an open port, and the relay forwards only what they encrypt for each other. Phone access is experimental and off until the user turns it on. [The phone app](../../../../docs/guide/reference/phone-app.md) explains how each screen works, and this card does not repeat those details.

- **People:**
  - "Phone access" (`phone_access_enabled`) is in **Settings → Experimental** and at the top of **Settings → Phones**. **Settings → Phones** also shows whether the home is connected to Attn Cloud, and shows the last error when the home is not connected.
  - In **Settings → Phones**, the user pairs a phone with the profile on screen and sees its paired phones. Each paired phone has its own notification level, "Pause", and "Revoke".
  - Below the paired phones in **Settings → Phones**, the user chooses which agents of the profile notify its phones. That section also holds "Hold notifications while I'm at the computer" (`phone_hold_at_computer`, on by default).
  - "Phone notifications…" in an agent's sidebar row menu sets that agent's bell for all phones. The menu item appears once the profile has a paired phone or the agent has a bell set.
  - The phone app has four tabs: Queue, Garden, Notebook, and Pairings. In Pairings, the user scans a pairing code or enters its text, sets this phone's notification level, pauses the phone, and chooses which agents of the profile notify its phones. The bell on an agent's screen sets the level of that agent. Holding notifications while the user is at the computer can be turned off only on the computer.
  - On iOS, the user can send a file or text to an agent from another app's share sheet.
  - **Their own shell:** `attn session bell` sets an agent's bell, and `attn settings set phone_push.roles crew,builder` chooses which agents notify phones.
- **Agents:** an agent cannot pair a phone or send to a phone directly.
  - `attn ask` and `attn tell` notify the user's phone ([asks.md](asks.md)), and `attn turn open` notifies the phone when the agent stops.
  - When attn starts a run to deliver messages, the output of `attn agent inbox` ends by telling the agent what its stop leaves out. While the setting `queue_quiet_notifications` applies, which it does by default in queue flow, the text says that the stop opens no turn for the user. Otherwise, while phone access is on, it says that the stop does not notify the phone. Both texts name `attn turn open` as the way to reach the user.
  - `attn agent attachment` saves a file attached on the phone in the same way as a file from the computer.
- **Triggers:** the events in the next section notify paired phones without anyone invoking them.

## What notifies the phone

- **Events that notify:** attn notifies phones for a new ask, a new message from `attn tell`, a call waiting for approval, a failed run, and an agent that stops and waits for the user.
- **Which phones are notified:** attn checks these rules in order for each phone. First, a paused phone gets no notifications. Next, the agent's bell for that phone decides, or else the agent's bell for all phones decides. Without a bell, the profile's chosen roles silence agents whose role is off, although "Always notify asks" lets asks through from a role that is off. Last, the phone's own notification level decides. At the level "All", agents in the automations queue notify the phone only as "Attention" would, or when the user stopped them.
- **Levels:** "Attention" lets through asks, approvals, failed runs, and turns an agent opened, and holds back ordinary stops.
- **Bots:** what a bot writes notifies phones unless its chat is on screen in the desktop app or on a connected phone. A bot worker's stop never notifies a phone, and a worker's question notifies a phone only when it reaches the user, under the bot's name.
- **At the computer:** attn holds notifications while the user is active at a computer running attn. If the user is still needed when they lock the screen or give no input for `activity.presence_idle_seconds` (90 by default), attn sends the held notifications. Held notifications survive a daemon restart, and turning phone access off drops them.
- **When the reason is gone:** attn removes a notification from the phone once the user answers the ask, sends the agent back to work, or settles the turn.
- **When Attn Cloud is unreachable:** if the home cannot reach Attn Cloud, attn drops notifications that are more than two minutes old.
- **Answering from the notification:** the user can answer an ask from its notification only when the ask is one free-text question or one question with up to three short choices, and nothing else. Amending the ask removes that notification and sends no new one. The user can dismiss a message from `attn tell` from its notification when the notification shows the whole text. The notification of an agent that waits offers "Reply", which sends the user's words to the agent. The notification of a chat's waiting call offers "Now" and "Refuse", and also "Always" when the user can allow that kind of command for good. When the call is too long to show, the notification offers only "Refuse".

## Asks on the phone

- The phone lists open asks and asks answered in the last day, including asks from snoozed agents, which send no notifications.
- When an ask has only one single-choice question, tapping a choice sends the answer at once, so the user adds a note or a file first.
- The phone cannot add a condition to a choice, and shows only conditions sent from the computer.
- An unfinished ask answer stays on the phone while the phone app runs and does not show on the computer.
- Tapping "Run" on a command opens that command's terminal full screen.
- An ask too large for one message shows its size and must be answered on the computer.
- When an ask is stranded because no agent would get the answer, the ask says so, and the user can send the answer to the Chief if the profile has one.
- An ask with more than one recommendation offers "Accept all recommended".

## Differs

- **Profiles:** each profile needs its own pairing code, and the phone app merges all pairings into one Queue.
- **Bots:** a bot's question is a card in the bot's chat, and both the ask's row and its notification open the chat at that card. A bot's workers and routine chats are not in the phone's lists. The user opens them from the bot's chat or details, and Back returns to where the user came from. The details show a read-only view of the bot page ([bots.md](bots.md)), and open on Workers while a worker is busy.
- **Crew:** the phone cannot close a crew member.
- **Modules:** the phone draws a module's chat cards and, with `modules_enabled`, surfaces that an ask or chat links to, with working buttons and fields. With `board_enabled` too, Notebook lists, adds, renames, deletes boards. iOS accessibility misses board buttons.
- **Chats and terminals:** an unsent message to a chat is shared between the phone and the computer. An unsent message to a terminal stays on the phone and takes no photos or files.
- **Files in a chat:** if the user attaches a file in a chat or an ask and does not send it within an hour, attn deletes the file. By contrast, a photo attached in a chat stays with the chat's unsent message.
- **Going back in a chat:** the pen under a message, ‹ 1/2 › and the tree button show an earlier place in a chat. Nothing changes until the user sends a message from there. Files changed since then stay as they are unless the user taps "Restore files". The panel also says how many messages the agent forgets, and "Summarize" has the agent write a summary of them first. Only some harnesses can write one.
- **Plans:** Review on a seed or a note keeps the user's marks on the phone until one Send. The marks go to the seed's tender, or to the Chief for a note or an untended seed. An agent answers each mark with `attn review reply`, and the phone compares the plan with the text that was marked. The computer shows neither the marks nor the answers.
- **Always:** a rule that "Always" makes holds in every chat of the profile until the user revokes it at the call, in **Pairings → Approvals**, or in Settings on the computer. A chat on YOLO does not ask even after that.
- **Linked files:** a tap on a file link in an ask, a chat message, a seed or a note saves the file on the phone, which keeps it for seven days. If the connection drops during a download, the download goes on from the saved part. When the file of an ask or a chat message is gone, the phone opens the copy that the home made.
- **Mentions:** in a chat or an ask, an agent's full session id is a link, as a seed's id and hyphenated slug are. A name that attn does not know stays plain text. A home below Home Gateway api 41 links ids only, and one below api 37 links neither. After following a mention in an ask and going back, the user returns to the unfinished answer.
- **Offline:** when the phone cannot reach the home, the phone keeps its lists, marks them offline, and disables buttons that need the home. Boards opened on it in the last week still open. Comments and Board changes wait on it until then. "Forget" asks the home to revoke the phone first. When the home is offline, refuses, or is too old to revoke a phone, the app warns that notifications go on until the user revokes the phone there.
- **Outposts:** phones reach an outpost's agents through the home, and only the home connects to Attn Cloud. **Settings → Phones** on an outpost explains that phones connect through the home.
- **Versions:** a home refuses a much older phone app and asks the user to update it. A newer phone app hides features an older home does not support.
- **Terminal size:** a phone showing a terminal takes part in deciding the terminal's size, as [terminals.md](terminals.md) describes.
- **Wide windows:** in a window at least 700 points wide, such as on an iPad, the list stays on the left and the opened item appears beside the list.
- **Android and iOS:** on Android, "Refuse" on a notification takes a reason, whereas on iOS it refuses at once.
- **Idle cost:** when phone access is off, the daemon holds no connection to Attn Cloud. When phone access is on and no phone is connected, the home sends one ping every 15 seconds.

## Traps

- A daemon without `ATTN_CLOUD_URL` in its environment connects to the real Attn Cloud as soon as phone access is on. The checks start a stand-in for Attn Cloud on this computer and restart the daemon with the stand-in's address.
- The stand-in phone in the checks runs the phone app's own connection code and needs `pnpm --dir mobile/core install` once.
- The checks whose names begin with "In the phone app" need an Android emulator with the app installed, and print "not run" without an emulator. Running `run.sh <instance> --display --emulator <avd>` starts an emulator and sets `HANDSET`. Because these checks erase the app's pairings, they refuse a real phone.
- To build the app for the emulator, follow [the app's guide](../../../../mobile/app/AGENTS.md#running-locally) with two additions. First, `mobile/app` must hold a `google-services.json`. Any file naming the package `codes.attn.mobile` works, but without the real file the app shows "attn could not set up notifications" in red and gets no push notifications. Second, because the stand-in Attn Cloud has no TLS, add `android:usesCleartextTraffic="true"` to `<application>` in the generated manifest after prebuild.
- Rebuild and reinstall the app after any change to `mobile/`, because the checks test the installed app.
- An emulator has no camera to scan a pairing code, so paste the code's text in Pairings. A pairing code expires after ten minutes and pairs one phone.
- Because `adb shell` reads standard input, pass `</dev/null` when running it inside a loop.
- `uiautomator dump` fails while anything on the screen moves, and a running turn's timer ticks each second. The checks turn animations off and set the emulator's clock back one hour so the timer stays at zero, and undo both at the end.
- Known fault: a bot's details and a module's cards are missing from Android's accessibility tree, so neither `uiautomator` nor a screen reader sees their contents. Use screenshots and coordinates when checking those screens.

## By hand

- **Notifications on a real phone:** install the beta app, pair it with your own instance, lock the computer, and have an agent ask a question with two choices. The notification offers both choices, and tapping one sends that choice to the agent without opening the app. Repeat with a call waiting for approval. On Android, "Refuse" asks for a reason. Tapping a notification opens its ask or chat.
- **Camera and photos:** on a real phone, scan the pairing code in **Settings → Phones**. The app returns to Queue and lists the profile's agents. In a chat, "Take photo" and "Paste photo" each attach a picture that the agent receives.
- **The share sheet:** on an iPhone, share a picture from Photos to attn and pick an agent. The agent gets a message with a command that saves the picture.
- **Gestures:** on a real phone, open the terminal of an agent with a long screen. Dragging scrolls back, a double tap returns to the bottom, a tap on a link opens it, and a long press selects text to copy. On an iPhone, open an ask from the middle of a long Queue and swipe from the left edge. Queue is where the user left it, as it is after `‹` and Android Back.
- **A plan's review:** on a simulator or a real phone, mark a few parts of a seed's body, close and reopen the app, and send. Have the agent edit the body and run `attn review reply` for each mark. The open review shows the changed words and the answers without a reload. Repeat with a note, and with `attn_docs_enabled` on and off.
- **A wide window:** on an iPad, open an agent from Queue. The list stays on the left. Make the window narrow, and the agent fills the whole window.
- **A bot's details and workers:** on the emulator, tap the "i" at the top of a bot's chat and take screenshots. Every tab opens, and none has a button that changes anything. While a worker is busy, the details page opens on Workers. Tap the worker to open its terminal, and tap Back to return to the details page. Close the worker, then tap the worker again. The tap opens its seed.
