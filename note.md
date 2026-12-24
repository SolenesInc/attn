# A bot starts only when attn's tools reach it, and attn repairs its own key

attn keeps a small secret file, its key for agent tools. attn signs a token with it for each agent, and the agent shows that token when it calls attn. When the file was damaged, every agent lost attn's tools until someone deleted the file and restarted attn. Bots got by with a second version of their instructions that named shell commands.

That second version is gone. A bot now always has attn's tools, or it does not start and says why:

```mermaid
flowchart TD
  need["Something needs the key"] --> loaded{"Loaded already?"}
  loaded -- yes --> use["Use it; the file is not read again"]
  loaded -- no --> read["Read the key file"]
  read -- "holds a key" --> use
  read -- "missing, or holds no key" --> make["Write a new key; log it if a file was replaced"]
  make --> use
  read -- "cannot be read" --> keep["Leave the file alone; read it again next time"]
  keep --> bot["A bot does not start and shows the error"]
```

Take a key file whose permissions are wrong. A message to a bot now fails with:

```text
attn cannot read its key for agent tools: open /home/ana/.attn/agent-key: permission denied
```

Make the file readable and press Continue in the bot's chat. The message goes out, and attn needs no restart.

attn never replaces a file it cannot read, because the key inside may be good and agents that still run hold tokens signed with it. A new key is written beside the file and then renamed into place, so a crash cannot leave half a key.

Other chats still start without attn's tools while the key cannot be read. The error shows where a failed start shows today; a card with Retry follows in later landings.
