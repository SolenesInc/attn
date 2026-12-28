# Ring for a bot's failed start when its worker's question is already in its chat

When a bot cannot start, a question of its worker goes to the user. The phone should ring twice: `run_failed` for the bot, and `ask` for the question. When the question's card was in the bot's chat before the push for the bot's session was worded, the phone got two pushes for the one question and none for the failure.

| Order | Before | After |
|---|---|---|
| The failed start is pushed first | `run_failed`, `ask` | `run_failed`, `ask` |
| The card is in the chat first | `waiting` "Asked you: What first?", `ask` | `run_failed`, `ask` |

The push for a waiting session takes its words from a card that is the newest news in the chat. A question has a push of its own, so `waiting_note` no longer counts its card.

## Checks

- `TestAQuestionThatItsBotLeavesGoesToTheUser` forces both orders. Before the repair, the second order failed with the pushes of CI run 52224342956. It passes 20 of 20 with `-race` on the rebased commit.
- Five neighbouring push tests pass.
- The test stays in Go, because the Rust kit has no phone, no Cloud Relay and no bots.

## Review

Two readers on Sonnet, one for the daemon and one for the test: no P0 or P1 findings.

Seed: s-0g67q4
