# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. Nothing of `codexshared`, `desktopentry`, `enrollment` and `tooldetect` is left out beyond what holds for all packages.

## All packages

- Go's tests that show wiring. The tests here compare values that Go prints (`internal/rustvalues`), hold conversations with stand-in programs, and let a phone and a relay written in Go speak with a Rust home (`internal/enginecompare/cloudlink_test.go`).
- The words of Go's JSON, WebSocket, TLS, regular expression, Noise and archive libraries. The words are those of the Rust libraries. attn's own words around them are Go's.
- A field whose name differs only in case is read as missing, and a message with a field that is given twice is refused. Neither attn nor the programs it speaks with write them.
- `null` for a list that is empty. `[]` is written, and both are read.
- A record inside a message that is given as a list. serde reads it field by field, where Go refuses it. The message itself is refused, as in Go.
- A name in `NO_PROXY` with letters outside ASCII. It holds for no server, so the proxy is asked.

## acp

- The shortest form of a price that is a whole number: `1.0` where Go writes `1`.

## artifactsnap

- The way Go reads a script that holds `<!--` and later a `<` before neither a letter nor `/`. Go takes the comment to be over. The page is read as the HTML standard says and as browsers read it.
- A file whose name is not UTF-8. The page keeps the reference, and the warning names the file as missing.

## cloudlink

- A stream that outlives its connection number. When the relay gives a number to a second phone, the stream of the first one ends; Go forgets it and leaves its reader waiting.
- The words `context deadline exceeded` for a registration that gets no answer in time. The link says that the Cloud Relay did not answer within 15 s, as it does for every other request.
- An expiry of a pairing code by the time the process has run. It goes by the wall clock, which is also what the relay goes by.
- A holder of pairing codes of any type. It is a number.

## codenav

- Failing a question about one file because another file that the server holds open can no longer be read. The server is told that the other file is closed.
- What a prepare command started and still runs when the daemon stops, and what a language server started and still runs when it exits. They are killed with it. Go leaves them running.
- A wait without end for the output of a server or a prepare command that has exited, when something that it started left its process group and holds the output. The wait ends 5 s after the exit. In Go a question about a file then waits until its own 2 minutes are over, and a stop of the server does not end.
- A stop without end of a server that no longer reads. It is killed 15 s after the stop at the latest.
- The order of the fields in a position. Servers read them by name.

## download

- A cancel that the error itself carries. The error is text, and the caller asks the context that it passed whether it ended.
- Asking the server to compress an answer in transit, and undoing that. The archive comes as it is.
- A file of a tar archive that is only partly there (sparse). The archive is refused.

## mcpserver

- Writing the answer. `serve` returns it, and whoever runs the HTTP server writes it.
- Letter escapes in the pattern of a schema that Rust's regular expressions do not have, such as `\Q`. The schema is refused when the server starts. attn's schemas have none.
- A malformed parameter in a `Content-Type`. The type before it counts.

## probetui

- A frame for a tick that came while the last one was drawn. The next tick draws.
