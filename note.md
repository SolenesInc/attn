The test that checks attn does not mistake its own save for someone else's edit no longer fails at random.

attn watches a file and waits a moment after each change before it reports it. If the file still holds what attn itself wrote, it reports nothing. The old test made a save, ended that wait, and replaced the file at once. Ending the wait does not mean the watcher has looked at the file yet. When the watcher looked late, it found the replacement and reported it, then reported it again when the replacement's own event arrived. The test took the second report for a leaked save.

The test now runs on simulated time and sends the file events itself, so the watcher has always finished looking before the file changes again. A second test still uses real file events from Linux, to check that only the file's own folder is watched and that an outside edit is reported.

Only tests changed. The watcher behaves as before.
