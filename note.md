# Errors in a chat are red

Everything that tells you something went wrong in a bot's chat is now in the theme's error colour, on the desktop and on the phone. Before, most of those words had the ordinary text colour or yellow, so a failure looked like one more message. The words and the layout are the same as before.

A run that failed, on the desktop and on the phone:

![A failed run on the desktop, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b4b7966d22af0290e32143bc543a20ff8d04e1c3ae1bdf2cf12e8ed6b049cfec.png)
![A failed run on the phone, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c0391992e6264c36dd4204c69e295625f0e37fd9a09daf9910ea2c52119921c8.png)

A limit that was reached. The raw error inside the card is red too:

![A limit on the desktop, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7091ed755c4ec3ece0a345b7f6cf67ceecdef66717c628ac661bb0fb6c01c14f.png)
![A limit on the phone, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ea54b7230ecaac6d69802696067bc11a09f7f649916f27e25f24f61f41df2409.png)

A change that the agent refused, both as the line in the chat and as the bar over the message field:

![A refused change on the desktop, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/57ed44356e29058e2525d76dc87cb7a39072769285eaaae4e3fcc5bbee448e7b.png)
![A refused change on the phone, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2a24d52407a6301ecde52bb3aed1281b9b6801f1a5311073654ef1429fb9a221.png)

A message that the other bot did not get, and that bot's own chat, where its agent did not start:

![An undelivered message on the desktop, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/32369e562319767bba855a83a414eda29fda2a4270405b31871b6b3982aa325e.png)
![An undelivered message on the phone, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/72935867b083a7478fa6679a52f31229584dfc603cb83a0f02673362853c38b9.png)
![A bot that did not start on the desktop, dark](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ab29d54c8368a8ff151a76094cafdb1f117134db211d9cab801ed3a66ac0cdfa.png)
![A bot that did not start on the phone, light](https://land-feed.caketroll.cloud/m/SolenesInc/attn/37a5f88cd06c15fc3de68b10f41df8e5a95630ebc37d9469a3a943568073ce37.png)

Ordinary chats use the same parts, so their errors are red as well. So are the error box of a module and the one of the launch card. Progress, waiting, approval requests and a run that you stopped keep their colours, because nothing went wrong there.

The small lines between messages needed one more step. The apps could not tell "the agent refused the change" from "the mode was changed", because both arrived as plain text. The daemon now marks the lines that tell of a failure, and both apps colour the marked ones.

Some colour schemes have an error colour that is hard to read on a red tint. On the desktop, the words there move a little toward the ordinary text colour until they have enough contrast.
