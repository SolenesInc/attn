# The Rust daemon makes, names, chooses and deletes profiles

The Rust daemon, which is in no build that ships, now answers the four `profile_*` commands. A profile is one user context: its own desktops, sessions, garden and settings.

```mermaid
sequenceDiagram
    participant A as App that deletes "Side"
    participant D as Rust daemon
    participant B as Another app that shows "Side"
    A->>D: profile_delete
    D->>D: delete in the store, with its facts, in one write
    D->>D: remove its files, chat logs and surfaces, give away its saved checkouts
    D->>B: the desktops of the profile used last, then its sessions, settings, garden, asks
    D->>A: the same, then the answer
```

The order is Go's, because an app draws what it gets as it comes: the desktops first, then what stands on them, then the answer.

## A client that stops sending still gets a goodbye

An app can close its sending half and go on reading. Go's daemon then sends a close frame. The Rust daemon ended the connection without one. It now writes the frame and waits for up to five seconds until the client has room for it.

## What waits for other features

- What the crew, the phones and the modules do for a profile that comes or goes is a named function in their `awaited.rs`, called at Go's place.
- The chats, pairing codes, file watches and live docs that a client drops when it leaves its profile are named in `daemon/unconverted.rs`.
- The questions to an app (`app_requests.go`) and the home's name on a phone (`home_name.go`) are converted. Nothing calls them yet.

## Checks

Four more tests of the Go daemon run against the Rust one: quick captures, browser favorites, module keys and an attached terminal, each across two profiles. A reader who did not write the code compared it with Go and found four small differences, all fixed: a goodbye that was lost when the client's buffer was full, a second copy of the step that gives away checkouts, a crew count that took unreadable members, and a log line. They have no test of their own, because the crew, the garden and the file watches that would show them are not converted.
