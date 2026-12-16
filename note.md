Test peers now restore an attach snapshot the way the app does: through libghostty, keeping the VT that redraws it. Before, `testworld.Peer` stored the snapshot's binary payload as screen text, so a line wider than the terminal had row-header bytes in its middle. The OpenCode terminal test scraped its launch id from such a line and sent those bytes as the `X-Attn-Launch` header (CI run 49845353485). This only happened when the peer attached after the line was printed.

New regression test: `TestAClientAttachingAfterALineWiderThanTheTerminalSeesTheLineWhole`.
