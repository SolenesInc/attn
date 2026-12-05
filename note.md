New crate `native/crates/attn-tile`: the host that runs each scripted tile in its own fenced Luau VM, with a canvas and attn's nodes. Nothing uses it yet; the app's and the phone's scripted tiles will (plot s-77kjcb).

Each frame the host charges tiles for the drawing time they caused, so a heavy tile slows itself rather than its neighbors, and a hidden tile runs nothing. Every limit carries the measurement behind it; `cargo run --release -p attn-tile --example measure` reruns them. Linking Luau adds about 2.5 to 2.9 MB (3.8%) to the app binary once the app uses it.
