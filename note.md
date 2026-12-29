# Store a streamed line of a chat in one commit instead of four

Lands 39291842d0 again, which acaf5cd58f took back, with the order after a restart fixed.

**What changes.** A chat's task stays while the agent's run is open, instead of being created and ended for each line. The log's checkpoint can finish, so the log is written from its start again.

| measured on 39291842d0, load 21 to 25 | before chat tasks | main | this |
|---|---|---|---|
| commits per streamed line | 1.0 | 3.7 to 4.0 | 0.8 to 1.0 |
| log per streamed line | 12.9 KB | 92 to 98 KB | 23 to 29 KB |
| disk syncs in 500 lines | 5 to 10 | 310 to 555 | 10 to 20 |
| commits per message | 4.6 to 4.8 | 10.3 to 10.7 | 7.5 |

**What is new since 39291842d0.** After a restart, a stop that the last daemon owed the agent could reach it before the first read, so a turn was told only as it ended. `Chat::stop_soon`, which every stop of a followed agent passes, now waits until the agent's first step is over: one step, not until the journal is at rest.

**Checked.** Five new plays, one for each way to stop too early: each fails 16 of 16 on main and on the version before this one, and passes 40 of 40 here, on 4 CPUs. The 115 plays with a daemon that restarts, dies or stops, 40 times each on 4 CPUs: 0 of 4,600 failed here, 1 of 4,400 on main (`a_chat_whose_start_took_each_daemon_with_it_fails_the_message`).

**Limits.** A stop that had begun as a task when the daemon died is still completed before the first read. The cost table was not measured again on this version; it is due on main.
