# A restart test no longer fails when the app connects late

TestARestartAsksForAVerdictOnlyOnAReplyThatHadNone waited for an update although the app's first snapshot already showed the restored session. Seen once in a whole list on main.

With the app connecting 3 seconds late, the old test failed 9 cases in 3 rounds and the new one none. attn itself is unchanged.
