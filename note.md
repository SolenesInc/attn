After a user presses Esc, attn's own input (rings, other agents' mail, ask answers) now waits until their next prompt or 5 minutes after the stop, whichever comes first. Before this, it waited for the next prompt with no limit. Claude Code refuses a mod's submit after Esc until someone types, and a prompt queued before the Esc runs without lifting that refusal, so mail sat for 13 minutes in the case that started this (seed s-8vstyp). Once the hold ends, attn types the input into Claude's terminal, which lifts the refusal, and a stopped Sigma chat takes it and resumes. The user chose the 5 minutes.

Before, in the stuck case:

![The band before: sent with your next prompt](https://land-feed.caketroll.cloud/m/SolenesInc/attn/39fd7b26759acc0cdf274823aeecfc70692fe0a5f64a49bcb2f6ad0078bd7153.png)

After, on a real Claude Code 2.1.337 with the user's prompt queued before the Esc. The sender is told `queued (the user stopped the target; lands after the user's next prompt there, or in 4m43s at most)`, and the band reads:

```
Waiting in attn — sent after your next prompt, or 5 min after you stopped
❯ 📬 You have unread items in your attn inbox. Run attn agent inbox to read them.
```

Five minutes after the Esc, the daemon logged `waited out the 5m0s stop hold … so attn types it`, and the model read the mail. The next message went through the mod again.
