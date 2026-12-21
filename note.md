Reopening a session now shows its seed as claimed again right away. Since yesterday (37ec6ba3f1), the app could keep showing the seed as ready and unclaimed until something else in the garden changed, because the push sent at the reopen still counted the session as launching.

This was the cause of the flaky `TestSessionCloseAndReopenRefreshItsGardenClaim`. The test now holds the reopen at the exact step that went wrong, so it fails every time without the fix.
