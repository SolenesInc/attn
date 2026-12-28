An automation can now run a shell command, with no agent, session or model. It suits upkeep such as a weekly `brew upgrade`.

- In a definition, write `command` in place of `prompt` and `launch`. In the form, choose **Runs: Shell command**.
- The lines run in the automation's folder with your login shell's environment. The first line that fails ends the run.
- There is no terminal and no input, so a command that asks for a password fails instead of waiting. It also ends at its time limit, 30 minutes unless you set another.
- While one runs, a second run of the same automation is refused. **Stop** and `attn automation stop <id>` end it with everything it started.
- When attn quits, updates or crashes, the command ends too. Its run shows as failed and is not started again, because part of its work may be done.
- Output stays in a private file, about the last 256 KB. `attn automation output <id>` and the drawer read it. It is never logged.

```yaml
command:
  run: |
    brew update
    brew upgrade
  time_limit: 30m
location: {type: directory, path: /Users/me}
```

A failed command shows in the drawer with its last lines and **Run again**. It sends no push to the phone, like other runs without a session.

The form:

![The form with a shell command](https://land-feed.caketroll.cloud/m/SolenesInc/attn/48fa7704c4c635210b69d1c4c4caea21c315b33f25006984656d93c08d30c604.png)

A command while it runs:

![A running command and its output](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1fae44df247cb5793c6a2be88b4855c13264fbc2eba1cbc296842b3d1aac460b.png)

Two failures, one a question that nobody could answer and one an update of attn during the run:

![Failed commands with their last lines](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e2668ace1bc8cd6ada34f241ff58d5872d52a1511d99840a7d07f3cd37408b53.png)
