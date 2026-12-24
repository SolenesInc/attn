The Rust daemon can now do what the Go daemon does with the world around it: speak with phones through the Cloud Relay, ask language servers and Codex, download programs, answer agents over MCP, and fold a page into one file. Nobody runs this code yet. It is in no app, package or release, and the Go daemon does not call it.

Eleven Go packages became one Rust crate, `rust/attn-network`, with one module for each. The diagram shows who each part speaks with.

```mermaid
flowchart LR
  subgraph crate["rust/attn-network"]
    cloudlink
    codexshared
    codenav
    download
    mcpserver
    others["acp, artifactsnap, desktopentry,<br/>enrollment, probetui, tooldetect"]
  end
  phone["Phone"] <-->|sealed messages| relay["Cloud Relay"]
  relay <--> cloudlink
  codexshared <--> codex["Codex's shared server"]
  codenav <--> ls["Language servers, such as gopls"]
  download --> web["Release archives"]
  agent["Agents"] --> mcpserver
```

The Rust and the Go have to answer alike, because phones, relays and agents will not notice the change. So Go prints its answers to a list of questions, and Rust is asked the same ones. For the conversations, a phone and a relay written in Go speak with a home written in Rust: they pair, send messages up to the largest size, push, lose the connection and come back.

A few answers differ on purpose. For example, when a file that a language server holds open turns into a folder, Go fails the next question about any file. Rust tells the server that the file is closed and answers. `rust/attn-network/LEFT_OUT.md` lists every such case.

The one part in use is small: the Rust daemon now takes its id from this crate instead of a copy of its own.

A script of the comparison between the two daemons also sometimes stopped with "database is locked" before it compared anything. It opened one database from two programs at once, and now it opens them one after the other.
