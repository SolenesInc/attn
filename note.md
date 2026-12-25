**Forget this install** now works when the file that names your install is damaged.

When usage sharing is on, Attn keeps a token in `analytics-token` in its data folder. It names this install to the service that collects the records. If that file was damaged, the upload stopped and told you to use **Forget this install**, but the button read the same file first and failed with the same message. Only deleting the file by hand helped.

The button now starts a new install, and the next upload goes through. One thing it cannot do in that case is delete what the server already holds, because the lost token was the only name the server knows for that data. So Settings does not say that the install was forgotten. It says:

> Started a new install. The file with the old one's token was damaged, so what the server holds stays there.

With a good token nothing changes: the server's copy is deleted first, and when the service cannot be reached, nothing changes on your machine.
