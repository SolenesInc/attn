Three fixes to the Notebook live editor's reconnect and caret handling, found by the review of main:

- A word deleted while the app was disconnected now survives another writer changing a different word of the same line. The reconnect diff now cuts lines and then words, as the daemon's reconcile does.
- After a reconnect, an op the daemon had already applied is no longer sent again when another writer also wrote meanwhile (D23's exception).
- Typing after another writer replaced the text just before the caret lands after the replacement, and so does the caret after an undo. A pure insertion at the caret still leaves the caret before it.

Trade-off: the app's diff keeps every changed range apart, unlike the daemon's attribution diff, which joins close ranges, because a joined range would swallow the user's edit between them.

Acknowledged flakes (owner s-79cgnv, diagnoses in note n-4wrj4g; neither is in this diff): go ./internal/daemon TestARoutedStartGoesToTheLeastBusyMachineThatCanTakeIt and go ./cmd/attnd TestRoutedStartsSpreadOverTheMachinesCloneWhereTheyLandAndFollowAPin.
