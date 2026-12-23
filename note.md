# An answer to a bot's question counts as your act once

When you answered a bot's question, attn counted every delivery of that answer as something you had just done, also when attn itself was delivering it again. That caused two bugs:

- One answer to a bot whose agent could not start made attn start that agent over and over.
- An answer that Stop had withdrawn came back, ended the Stop and started a new turn.

attn now records your act once, when it saves your answer. Delivering the answer again lifts neither a Stop nor a refused start. A follow-up on an answered question counts as your act too.

If attn dies between saving an answer and lifting the Stop, the answer waits for your next act or for the end of the 5-minute hold.
