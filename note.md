The test that replays old phone versions against today's daemon no longer fails by chance on macOS. Nothing in the product changed.

The test plays back what a phone of each past version sent and checks that the home still answers in a form that phone can read. One step opens the phone's cards while Keel, a crew member, is still starting. The home first sends every card, with Keel's row unfinished, and about 10 ms later sends Keel's finished row alone. A real phone keeps the latest row of each card, so it ends up with everything. The test wanted every finished row in a single message, so it waited 60 seconds and failed.

The test now keeps the latest row of each card across messages, as a phone does. It still fails when the home really drops a field: with one field removed from Keel's row, the replays of versions 59 and 65 failed.

An earlier repair waited for the shell's row to finish before the replay began. That covered the same mistake for one row, so it is gone.
