# A helper that ended early no longer leaves a process running on a Mac

When a helper's first process had already ended, attn killed the rest of its group only once, and a process that was being started at that moment could survive on macOS. That case now takes the same repeated kill as every other group.

Tests run: attn-rt and attn-adapters on Linux. No full Mac list, as the user decided. The shared kill was tested on a Mac for e295bec5be.
