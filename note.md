The app no longer goes quiet while a terminal moves to a new conversation (`/new`, `/clear`, `/resume`).

Since 0478225613, saving a session's state holds the event bus until that state is applied. A save made during a conversation move waited for the whole move, and every other update to every client waited with it. Such a save now lets the bus go on at once; its state is still applied when the move ends.

This is also what made `TestACandidatesTitleAndTurnSurviveItsOutcome` hang at random on main.
