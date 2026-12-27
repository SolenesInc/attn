# Bots see when an outside agent answers what they told you

A bot can tell you something without asking a question. When an outside agent
paired with attn wrote back, the bot read the words as if they were yours.
Now it reads who wrote them, as it already did for answers to its questions.

Take a bot, Ledger, that tells you "Three renewals are due." An outside agent
named Duet answers "Cancel the oldest."

Before, Ledger read:

```
They added:

> Cancel the oldest.
```

Now it reads:

```
Duet, the user's agent outside attn, answered "Three renewals are due.": Cancel the oldest.
```

What you write yourself, and your own words that an outside agent passes on
with `as_user`, reach the bot as before.

This landing also adds the heading "Sounds" to the recorded table of contents of
`attn guide`. Its test failed on `main` since the guide got that section.
