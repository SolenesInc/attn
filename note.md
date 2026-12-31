The attention-facts pause test no longer deadlocks during approval updates.

After synchronous state recomputation replaced the background resolver pass, recording an approval notification applies the monitor view inline before answering the client. The test paused view application and called `RecordNotification` synchronously before awaiting the pause point, deadlocking until the package timed out.

Running the notification call in its own goroutine matches the overlapping-transition test above it, lets the test inspect attention facts while the view is held at the pause point, and verifies the call finishes cleanly once released.
