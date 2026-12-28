The gate compiles the changed crates' tests while it builds attnd

A landing that changed a low crate, such as attn-store, first built attnd and then compiled the tests of that crate. Building attnd is mostly a chain of crates that wait for each other, so there was room beside it. One call of Cargo now does both.

The gate already did this when attnd itself was among the changed crates. It held back otherwise because the call also compiles attnd's own tests, and those once were large. Today they are one small file.

| A change in attn-store and attn-harness, on oma at a load of 15 to 27, five runs each | Before | After |
| --- | --- | --- |
| Median seconds until attnd and the tests are built | 39 | 26 |
| Median seconds of all landing tests | 47 | 35 |

For 26 crates, one by one, neither the crate's tests nor attnd compile again after the joint call. Two small crates, attn-livedoc and attn-markdown, still compile a few dependencies again when one of them is the only crate that changed, as before.
