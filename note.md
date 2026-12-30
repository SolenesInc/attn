Messages sent from the desktop app now stay visible in the chat queue tray as **Sending** while waiting for the daemon's answer, with any follow-up messages listed below them as **Queued**. Previously, a message left the composer as soon as it went on the wire and disappeared from the screen until the chat echoed it back, even while its request was still in flight.

Two edge cases where the desktop app could drop an in-flight or queued message are also fixed:

- **Switching profiles while a send is on its way.** Leaving a profile no longer discards a chat composer that still holds pending sends. Its in-flight send is marked ready to go again under the same request ID once you return to that profile (never sent while another profile is active), and if the chat closed while you were away, the daemon's refusal cleans up the composer and its local draft copy.
- **Popping a chat out while a send is in flight.** When the main window later hands its composer over to the pop-out window, messages already sent or queued in the pop-out are merged in order with their original request IDs preserved instead of being overwritten.

When the link between home and an outpost breaks mid-request (closed connection, timeout, cancellation, or an ended bridge), both desktop and phone now tell you `"No answer came back, so this may not have arrived."` rather than surfacing a raw transport error or assuming the message never arrived. The home no longer sends the retired `failure` payload on phone chat results, since phones read the error text and chat state directly.

Here is how an outpost link drop and a desktop profile switch now behave without losing or duplicating a message:

```mermaid
sequenceDiagram
    participant App as Desktop / Phone
    participant Home as Home daemon
    participant Outpost as Outpost daemon

    App->>Home: chat_send (request_id R1)
    Home->>Outpost: place delivery (R1)
    Note over Home,Outpost: Bridge closes before answer
    Home-->>App: failure ("No answer came back, so this may not have arrived.")
    Note over Outpost: R1 stored as done
    Note over Home,Outpost: Link returns
    App->>Home: chat_send (R1)
    Home->>Outpost: place delivery (R1)
    Outpost-->>Home: stored outcome (once)
    Home-->>App: ok
```
