# The links between machines, and updates, in Rust

attn runs one home and any number of outposts: other machines whose sessions the home shows. The two talk over the **bridge**, one connection that carries commands, terminal output, files and events. This landing adds the bridge in Rust, with the code that builds and installs attn on an outpost, and the code with which attn updates itself. It is the new crate `rust/attn-links`.

Nothing that ships uses it yet. The Go daemon runs as before. The Rust daemon will use this crate when its own files are converted (seed `s-ybcemz`).

## A Go side and a Rust side understand each other

The home and its outposts can only run the same build, but the Rust must keep every promise that Go keeps on the wire. So the Go tests now start a second program in Rust and let the two speak with each other, once with Go as the home and once with Rust as the home:

```mermaid
flowchart LR
  subgraph one["Go home, Rust outpost"]
    G1[internal/bridge] <-->|one TLS connection| R1[rust/attn-links]
  end
  subgraph two["Rust home, Go outpost"]
    R2[rust/attn-links] <-->|one TLS connection| G2[internal/bridge]
  end
```

A test cuts the connection 40 times in each direction, at another place each time. Both sides must notice, and the next connection must carry on: a terminal goes on at the byte where it stopped, and an event that was not acknowledged comes again.

The connection's own code (TLS with a post-quantum key exchange) was in Rust already, in `rust/attnd-linked`, and the Go daemon uses it today. The new crate uses the same code and leaves it as it is.

## An update that stops part way leaves what Go leaves

An update replaces attn's own programs, so a stop in the middle matters. Go runs each update, build, install and check in a test folder, breaks it at each step, and writes down which files, commands and messages are left. The Rust must leave the same. None of this touches an installed attn.

## What is left out

The bridge over SSH leaves attn on 2027-01-21 and was not converted. A peer that still speaks it is reported as an older build. `rust/attn-links/LEFT_OUT.md` lists every other difference, most of them the words of a library's error.
