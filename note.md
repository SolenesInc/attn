# The Rust daemon can keep secrets in the same keychain entries as Go

Nothing changes in the attn you run. The daemon there is still the Go one, and no part of the Rust daemon calls this yet. The Rust version of attn's database code will use it next.

attn keeps secrets, such as an API key that you paste into Settings, in the machine's keychain: Keychain on a Mac, and the desktop's Secret Service on Linux (GNOME Keyring, for example). When the Rust daemon replaces the Go one, your secrets have to be there still, and going back must work too. So both write the same entry.

| | Mac | Linux |
| --- | --- | --- |
| Entry | service `attn`, account `<daemon id>/<setting>` | attributes `service=attn`, `username=<daemon id>/<setting>` |
| Value | base64 behind the mark `go-keyring-base64:` | the text itself |
| Reached through | `/usr/bin/security` | the session's D-Bus |

On a real GNOME keyring, made for the test, each daemon read, replaced and deleted what the other had written:

```
go sets "päss\nword"          rust reads "päss\nword"
rust sets "from rust é"       go reads "from rust é"
go deletes                    rust: the keychain has no item for two
```

## When the keychain asks you first

A locked keychain can show a prompt and wait for as long as you take. Each call therefore runs on a thread of its own, so a prompt that nobody answers holds up nothing else.

```mermaid
sequenceDiagram
  participant D as Daemon
  participant T as Thread of this call
  participant K as Keychain
  D->>T: store the secret
  T->>K: unlock
  K-->>K: shows a prompt
  Note over D: goes on with other work
  K->>T: unlocked, or dismissed
  T->>K: write the entry
  T->>D: stored, or why not
```

Linux gains one library for this, `zbus`, which speaks D-Bus. It starts nothing until a secret is read, and nothing of it is in the Rust daemon's binary yet.

## The test clock

The clock that tests step by hand can now also start work at a time of day, not only after a delay. Work can also tell the clock that it is only waiting for something outside, so the test may go on. The code for quiet hours and phone alerts needs both when it moves to Rust.

## A test that hung now and then

One test of routines kills the program that hosts an agent and then writes to its chat. Sometimes the chat was still talking to the dying program, and then it waits a second before it tries again. The test's own clock never let that second pass, so the test hung. It now does. In the app, the same moment only makes the error appear a second later.
