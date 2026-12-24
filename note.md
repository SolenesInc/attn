# Refuse a live document whose stored text is not UTF-8

Repairs a mistake of b66fd6b1bd, which made every column of the Rust store read with U+FFFD for a bad byte. For a live document and an attndoc sidecar that is wrong: they are written back whole, so the next save would have stored the altered text. They are refused again, as the seed asks.

Only the Rust daemon uses this code, and no app or release has it.

The new test fails without the fix. An independent reader compared both files with their Go and looked for other text that is written back whole. What they found are names, titles and secrets, which reach attn as JSON and so are always UTF-8. LEFT_OUT.md says so.
