Nothing changes for anyone who uses attn. This landing adds more of the daemon's Rust, which no app and no release contains.

attn's daemon is moving from Go to Rust, one group of packages at a time. This group holds the rules about seeds, desktops and the crew: when a seed may move, what a plot's checks say, which desktop a window lands on, how a crew member's letter is filed. They decide things and wait for nothing, so they live in one crate, `attn-garden`, that the store and the daemon will call once they are converted.

The Rust daemon that developers run already calls the layouts and profiles. The rest has no caller yet.

```mermaid
flowchart LR
    go["Go packages<br>garden, crew, layouts, profiles, inbox"] -->|print their answers| values["values.json"]
    values -->|compared in tests| crate["attn-garden (Rust)"]
    crate -->|layouts, profiles| attnd["Rust daemon<br>developers only"]
    crate -.->|later: seeds, crew, inbox| attnd
```

Go stays the reference. A Go test asks both sides the same few thousand questions, writes down Go's answers, and the Rust tests must give the same ones. When Go changes, that test fails until the answers are printed again.

One answer differs on purpose. A crew member can have an icon of its own in SVG, and attn draws a small picture of it for the phone. Go's drawing library makes lines half as wide as the file asks, squares off round line ends and fills holes. The Rust one draws what the file says, so some icons will look bolder on the phone once the Rust daemon runs. Masks and clip paths are still left out of that picture, because a few of them in a row can keep the daemon drawing for minutes.

`rust/attn-garden/LEFT_OUT.md` lists everything that was not carried over, and what happens instead.
