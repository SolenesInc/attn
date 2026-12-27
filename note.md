Two Attnx tests sent words before the turn ahead of them had ended. The product does what it should.

`TestAnAttnxLimitFollowsOnlyGoUntilTheResetUnlessTheUserSendsAnyway` failed on main (run 52133593333): `answerTo` returns when the answer shows, so "seven" went out before "six" ended, and the test took the end of "six" for its own. With the stand-in attnx ending each turn 3 ms late it failed the same way in 1 of 25 runs. Now it passes 100 of 100 with that delay.

`TestWordsSentToACompactingChatJoinTheRunThatCompactsAndWaitOutACompactionOnRequest` had the same race, shown with a 300 ms delay, and is fixed too.
