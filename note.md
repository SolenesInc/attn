A test on main failed since the landing that publishes an event for each new message. Only the test changes here. attn works as before.

attn deletes old events from its log once an hour, but never an event that a listener has yet to look at. The new listener does not care about garden events, and it notes that only at its next look, which comes every five seconds. The test moved its clock two hours in one step, so the clean-up ran before the look and rightly kept the events. The test now waits for two clean-ups. A running attn has those five seconds many times over between two clean-ups.
