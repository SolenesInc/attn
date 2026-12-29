Two repairs in tests, with no change for a person using attn.

The tests of a bot's routines no longer fail when they run just before a full hour. Their clock started at the real time of day, and the routine in them is due every full hour, so close to the hour it also ran by itself. The clock now starts one minute past the hour.

Another test waited for attn's background jobs twice, because two agents had repaired it at the same time. One of the two waits is gone.
