# A bot knows how much of its chat you have not seen

A bot now has the number of its messages that you have not seen and the time of
its last one. The sidebar's bot row and the phone show them in changes that
follow, so nothing looks different yet.

- `unread` counts the bot's messages, its open questions and the routine runs
  that could not finish, since you last saw its chat or settled its turn.
- `last_line_at` is when the bot sent the message that its row shows.
- Modules read both on a bot. A phone reads them on the session of
  the bot's chat, since API 50.
