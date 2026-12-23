A bot's routine now follows the home's clock. "Weekdays at 08:30" means 08:30 wherever the machine is, so it moves with a Mac that travels. Before, a routine kept the time zone of the machine that made it.

A routine has a time zone of its own only when someone names one, as in "4 pm in New York". Then the schedule says so, "Weekdays at 16:00, New York time", and the routine keeps New York's clock when the home moves. An empty `time_zone` in `routine_set` puts it back on the home's clock. A routine that skips missed runs now says that too.

Trade-off: after a move west past a time that already ran, a routine that catches up runs once more that day.

![The bot's page and the change cards](https://land-feed.caketroll.cloud/m/SolenesInc/attn/960c6aca5d8eecbfad4eb33bd08626fc50d4466ec95c86eeb02dd69503f509f8.png)

![The form with a named time zone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d184a44c9a21dba0d61ec42bcffbbb3ae240e5cfccce1033503fb91a944a77ff.png)
