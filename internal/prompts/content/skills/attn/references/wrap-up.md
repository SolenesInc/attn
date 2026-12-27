# Wrap up

When the user asks you to wrap up, to close yourself, or whether they can close
you, they believe your work is done or do not know what is left. Find
what is left, settle what needs no decision, raise what does, and close
yourself when nothing remains. Do not stay open for delegates that are still
running. They keep working after you close, and their seeds keep their
reports.

Check, don't recall. Before you decide nothing is left, read the seeds you
tend (`attn presence --seed-ids` lists them), the sessions you dispatched
(`attn session list --tree`), and the files you wrote outside a seed folder.

## Hand over

Give each live delegate the context the delegate lacks and will need after you
close. Write the context on the delegate's seed. When the delegate needs the
context now, also run `attn agent msg <seed-id> "…"`.

## Clean up without asking

- Attach the files a reader needs to the seed they support. Scratch directories
  do not outlive you.
- Bring seed bodies and handoff notes up to date with what you learned.
- Settle each growing seed you tend that has no open wait: harvest seeds whose
  outcome and verification are complete, park unfinished work, wither abandoned
  work, or set a wait.
- Close your asks that no longer need an answer. Leave what you sent with
  `attn tell` unless it is now wrong, because closing it removes it before the
  user reads it.

## Raise what needs the user, and stay

Put these in one `attn ask`, and do not close while it is unanswered:

- decisions still open
- decisions agreed but not yet acted on or dispatched
- work for another agent, including a review or merge a delegate waits on
  you for
- verified, high-impact follow-ups you found that you could not finish here.
  Raise them instead of planting them, so the user sees them. Drop P2 polish,
  unverified suspicions, and anything on the fence.

When the answer arrives, act on it, then close.

## Close yourself

When nothing is left to raise, run:

    attn agent close --self -m "<what you settled>"

The close is immediate, so write everything first. Your session stays in the
ledger, and attn notes the reason on any seed you still tend.

attn refuses the close when it would leave work or mail behind, such as a
growing seed without a wait or an ask whose answer no agent would receive, and
says what to settle. See "Closing a session" in
`attn skill --reference converse-and-observe` for the full list of refusal
rules. A crew member's session, the Chief's included, stays open after the
wrap-up.

A wait on a seed you tend stays open after you close, so attn resumes your
session when the wait ends. If you do not want to resume, clear the wait with
`attn seed wait <id> --clear`, then park, harvest, or wither the seed before
closing.
