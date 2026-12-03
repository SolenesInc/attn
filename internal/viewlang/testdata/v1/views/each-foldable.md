:::data file="chats.json"
:::

:::commands
reply: confirm="Send to {who}?" ./reply {id}
:::

::::each chats foldable
### {who} · {said}

:::list messages
title: {text}
aside: {at|ago}
:::

:::entry reply
Reply
:::
::::
