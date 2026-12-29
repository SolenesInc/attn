Sending a bare `/model` or `/effort` in a chat composer now opens the desktop route picker instead of round-tripping through the daemon or failing when no argument is given. Both commands clear the composer draft and its synced copy on send.

When the current harness or model does not expose configurable effort levels, bare `/effort` clears the composer and shows a toast saying `"Effort is not configurable for this model."` instead of opening an unusable column. Commands that include an argument (`/effort high`, `/model <id>`), attached pictures or files, or a go-back edit continue down the normal send path to the daemon unchanged.

### How the send path handles bare commands

Before the composer checks sign-in or builds a chat send request, `talk::say` inspects the trimmed draft when a chat supports model selection and carries no attachments or go-back edit. Bare `/model` opens the route picker directly — including before sign-in, so switching to another harness or connection stays one command away. Bare `/effort` checks the chat's resolved route view first: if effort levels are available or the model catalog is still loading on a discovery harness, it opens the picker focused on the effort column; otherwise it notifies the user without sending anything to the daemon.

This flow shows where bare `/model` and `/effort` branch off the normal chat send path.

```mermaid
flowchart TD
    A["Composer submit (talk::say)"] --> B{"Model-named chat, no attachments, no go-back?"}
    B -->|No| S["Normal send (ChatSendMessage)"]
    B -->|Yes| C{"Trimmed text"}
    C -->|"/model"| M["Clear draft & sync, open Model picker"]
    C -->|"/effort"| E{"Effort levels available or catalog unready?"}
    C -->|"/effort <arg>, /model <arg>, other"| S
    E -->|Yes| EP["Clear draft & sync, open Effort picker"]
    E -->|No| N["Clear draft & sync, toast: Effort is not configurable for this model."]
```

### Live app behavior

Typing `/` in an Attnx chat lists attn's built-in commands (`/compact`, `/effort`, `/model`) with command icons alongside the session's skills with skill icons.

![Attnx slash command drawer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ae156ff446eef014e623864c8b034098eed6c582857f620170dcf28cea9dcae3.png)

Completing `/effort` and pressing Enter clears the composer and opens the route picker directly on the effort column (`high` selected for GPT-6.1 Terra).

![Attnx Effort picker opened from bare /effort](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f6d28eb73cf2669fe7675ff1160089be6f96b81c68b64ec2239aa79a01223ef7.png)

After switching effort to `medium`, sending bare `/model` clears the composer and opens the route picker on the model column with the updated route reflected in the chat footer.

![Attnx Model picker opened from bare /model](https://land-feed.caketroll.cloud/m/SolenesInc/attn/54c6698cf73d469d4a00519dc0d545c4ccb0eacf2d6a5768afe50ebd8f244b40.png)

On OpenCode, where effort is not configurable, the slash drawer omits `/effort`, and submitting bare `/effort` clears the composer and displays the unsupported toast without opening a picker or starting a turn.

![OpenCode unsupported effort toast](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7e5974ec3d154f82e3114622539fc76553df50220ffb3c90de013c31ac02f24f.png)
