# Keep a bot's message seen when the user leaves its chat as it arrives

`TestAPhoneListsABotsChatWithItsUnreadMessagesAndTheTimeOfTheLast` failed once on main, in CI run 52597049939. It had found a real fault.

**What a person saw.** A bot's message comes while its chat is open, on the computer or the phone, and the person leaves the chat in that moment. The bot shows no number, as it should. The next message then shows 2, not 1.

**Cause.** attn asked twice whether the person sees the chat: once for the number, and once more to settle the turn. When they left in between, the number said seen and the turn stayed open.

**Repair.** attn asks once, before it writes the number, and settles the turn by that answer.

**Proof.** With a pause in that gap the old code fails with the message from CI. The new test `TestAMessageThatTheUserSawStaysSeenWhenTheyLeaveTheChatAtOnce` holds the daemon there: it passes 8 of 8, and fails without the repair. Five neighbouring tests pass 3 of 3 each. One Sonnet reader found nothing.
