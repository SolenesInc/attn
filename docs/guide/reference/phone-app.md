# The phone app

The attn phone app shows your agents on an iPhone: your crew, the queue of agents
waiting for you and the ones working, the agents waiting on their own work, and
the Garden, where you read seeds, add notes and move them. The phone reaches your computer through Attn Cloud, which relays
end-to-end encrypted traffic it cannot read. Phone access is experimental and
off by default.

## Install the app from TestFlight

The app is in beta and installs through Apple's TestFlight app, not the App
Store.

1. Ask the person who runs attn's App Store Connect account to add you as a
   tester. Give them the email address of your Apple Account.
2. On the iPhone, install **TestFlight** from the App Store.
3. Open the invitation email from TestFlight on the iPhone and tap
   **View in TestFlight**. If you are an internal tester, TestFlight lists the
   app without an email.
4. In TestFlight, tap **attn.codes**, then **Install**. The app shows on the
   Home Screen as **attn**.

TestFlight installs new builds as they come out when **Automatic Updates** is on
for attn.codes. A TestFlight build stops opening 90 days after it was uploaded,
so keep updates on.

## Pair the phone with a profile

A pairing connects the phone to one profile of one computer. The phone sees
that profile's agents and nothing else. Pair once per profile you want to see.
The app merges every pairing into one queue.

1. In attn on your computer, open **Settings → Phones** and turn on
   **Phone access**. attn connects to Attn Cloud.
2. Under the profile you want, click **Pair a phone**. attn shows a QR code. The code works once and expires
   after 10 minutes. Click **Show a new pairing code** for a fresh one. Click
   **Cancel**, leave **Settings → Phones**, or quit attn to end it.
3. On the iPhone, open attn, tap **Pairings**, then **Scan a pairing code**.
   Allow the camera when iOS asks.
4. Point the camera at the QR code. The app returns to **Queue** and lists the
   profile's agents.

## Talk to your crew

The **Crew** section comes first in the **Queue** tab, above your asks and every
other agent, with the Chief first. A member keeps its row whatever it is doing:
the row shows its state, and a member that is waiting for you still counts in the
waiting number at the top. With several profiles paired, each row names its home
and profile.

A member with a session opens like any other agent, and its session screen is
headed with the member's name. A member between sessions shows
that state: tap the row to start a session. The row shows progress until the
session arrives, and then opens like any other. If the computer refuses the
start, the row says why, and you can tap it again. If the session ends at once,
the row goes back to showing the member between sessions. A member on a computer or outpost the phone cannot reach
stays in the section and shows **offline**.

A computer that runs an older attn sends no crew data, so the phone lists its
members with its other agents and shows no members between sessions.

## Agents that are starting

An agent that is starting is listed under **Other agents** with the step its
start is on, such as making its worktree. If the start fails, the row says which
step failed and why.

## Agents waiting on their work

An agent that runs `attn seed wait` sleeps until something it named happens
or its deadline comes. The **Waiting** section of the **Queue** tab lists these
waits, soonest deadline first, as the computer's Waiting section does. Each row
shows the seed, the agent, the note it left itself, what else ends the wait
early, how the agent wakes, and how long until the deadline. A row in red says
why waking the agent would fail now.

- Tap **Wake now** to wake the agent at once with its note. A row whose
  resume is blocked offers no Wake now; resume it or hand it over on the
  computer.
- Tap **Cancel**, then **Cancel wait**, to end the wait without waking anyone.

**Ended today** lists the waits that ended in the last day, with what ended each
and whom it woke. The agents whose turn it is are listed under **Your turn**.
A computer that runs an older attn sends no waits.

## Notifications

The phone notifies you when an agent stops after your prompt or a
[Quick Capture](quick-capture.md), when an agent needs an approval, when an
agent that opened its turn with `attn turn open` stops, and when an agent sends
you an ask.

A stop that one of attn's own notifications started, such as a delegate's
message or a pull request update, sends nothing to the phone in any flow. In
queue flow with quiet notifications off, the agent still goes into your queue,
and the phone stays silent. If the agent opened its turn, such stops notify you
once for that turn. A run that Claude Code reports as failed, such as on a usage
limit, notifies you in any flow with "run failed" and no message text, so an
earlier answer never reads as the result of that run.

## Read and tend the Garden

The **Garden** tab lists the open seeds of every paired profile: plots with how
far their children have come, then the seeds growing, ready, blocked and
parked. Tap a seed to read it: its state and tender, its body, the seeds that
are part of it, its checks and the newest entries of its log. The seed stays
current while you read it: when an agent adds a note or edits the body, the
phone reads it again, and it catches up whenever it connects to the home
again, such as when the app comes back to the foreground.

- To add a note to the log, write it under **Log** and tap **Add note**. The
  note is yours, as one written on the computer is.
- To park, harvest, wither or replant a seed, tap the move, write the reason,
  and confirm. The move works as it does on the computer's Garden board: it
  moves a seed an agent tends, and the log records that you moved it.

Images in a seed's body open on the computer. A seed whose body is larger
than the phone can take in one message says so; read it on the computer.

When the phone cannot reach a profile, the Garden says so at the top, and does
not call a Garden it has not received empty. The profile's seeds stay in the
list as they were at the last connection, greyed and labelled offline,
unreachable or connecting, until the home sends its Garden again.

## Remove a pairing

- To remove a pairing on the phone, tap **Forget** on the pairing in the app's
  **Pairings** tab, or on a profile the queue lists as not connected. The phone
  asks your computer to revoke it first, so the computer stops sending that
  profile's notifications, then removes it. When the computer is not
  connected, refuses, or runs an older attn, the phone says that the profile's
  notifications keep arriving until you revoke the phone on the computer.
  **Forget anyway** then removes the pairing from the phone alone.
- To stop a phone reaching a profile from the computer, click **Revoke** next
  to the phone in **Settings → Phones**.
- To disconnect every phone at once, turn off **Phone access** in
  **Settings → Phones**.
