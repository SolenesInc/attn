# Close what an independent review found in the Rust database files

The review (s-v2mmm5) found no lost or changed rows. This fixes what it did find. Nothing shipped calls this code.

- A panic during a Rust backup is now that backup's error; a backup numbered at the limit wraps as Go's does.
- A backup under a folder named with `..` can be protected from pruning again.
- A copy whose close fails is removed, so the original is never deleted behind an incomplete one.
- There is one Rust implementation of Go's time parsing, in `attn_rt::golang`, for every crate. It takes a one-digit hour and writes years before 0 and past 9999 as Go does.

Checked: 1040 comparer folders and 690 stopped upgrades, 0 differ; Go tests on the Rust daemon; lint. A Mac run of these fixes is queued (51660825229 ran the first version of the commit).
