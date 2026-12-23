When GitHub has no Mac for a TestFlight build, it drops the build and calls it cancelled. The alert ran only on failures, so six builds in a row were lost and nobody was told.

The workflow now starts a dropped build again, up to 20 tries, which is at least five hours. It posts to Discord when it gives up, or when GitHub cancels a build for a reason the script does not know. A build that a newer one replaced, or that a person cancelled, stays cancelled.
