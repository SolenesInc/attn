Fixes three bugs in the silent phone push clears (8a05f8225):

- A quiet notification's run no longer clears the push for a turn the session still owes. Going back to work clears only when your prompt credited the run, or when the run resolved an approval push.
- Opening the phone app keeps the push of any session that owes you a turn, in any state. Home Gateway api 17 adds `turn_owed` to each session.
- Silent clears go only to phones that spoke api 17 or later at their last hello (`phone_pairings.api`), so older Android apps stop buzzing.

`session.state.changed` now also fires when a user run is credited, so the phone push can see the credit.
