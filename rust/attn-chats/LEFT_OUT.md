# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place, and each answer that differs from Go's.

## Everywhere

- JSON that cannot be read is worded by `serde_json`. A field name in another case is an unknown one. A field of the wrong type refuses its whole message, where Go keeps the message's other fields.
- What a chat stores of its program omits an empty list. Go writes `[]` for some. Both read either.

## chat

- `Open`, which only a Go test calls. A chat opens its connection by `Chat` itself.
- The `Adapter` and the chat part that each harness embeds in Go are one `Chats`, generic over what differs between the harnesses.
- When the daemon stops between a commit and its report, a failed run is reported as failed. Go can no longer read the run then, and reports that it ended.
- When the daemon stops while a program that was started waits for its first commit, the commit is made and the next daemon takes the program up. Go stops the program.

## approval

- An answer of the judge always reads. In Go it can also be an error, which no input leads to.

## acp

- A probe that is given up returns at once, and its program is stopped after that. Go stops the program and reads until its output closes.
- A signed-out agent that offers an empty list of options is told to sign in first, as one that offers no list. Go shows no models for the empty list.
- A message with no words and no pictures sends `"prompt":[]`. Go sends `null`. The app cannot send such a message.

## attnx

- An answer that attnx takes back past fewer than no texts keeps none. Go panics.
- When the newest release cannot be looked up in time, the error names the address without Go's words for the connection.

## streamjson, builtin

- Nothing.
