**Repairs `TestReviewBatchKeepsTheRepositoryFilterAcrossAnEdit`, red on main since af6976d50d.**

When you edit a review automation, attn drops the review requests it observed before the edit. af6976d50d moved the edit's timestamp to the daemon's clock but left the observation on `time.Now()`, so under a test's stepped clock the two were never comparable and a review started for a repository the edit had just excluded. Both now use the daemon's clock.

In production both were already the wall clock, so no user's daemon was affected. The test now steps its clock before the edit, because a stepped clock otherwise stands still; its assertion is unchanged.
