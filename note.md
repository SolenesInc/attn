An Attnx agent often waits for a program it started, such as a build. Until now a person could only stop the agent's whole run. attn's home can now stop that one program, or move it to the background so that the agent goes on working while it runs. The buttons are not in the apps yet: the desktop and the phone get them next.

Each running program in a chat now lists what a person can do with it. An app shows a button only for what is in that list, so it never has to guess from the program's status.

```mermaid
stateDiagram-v2
    state "Running, the agent waits" as F
    state "Running in the background, the agent goes on" as B
    state "Over" as O
    [*] --> F
    F --> B: move to the background
    F --> O: stop, or it finishes
    B --> O: stop, or it finishes
```

Say an agent runs a ten-minute build:

1. The build's row in the chat offers "stop" and "background".
2. The person moves it to the background. The agent hears that the build still runs, and goes on. The row now offers only "stop".
3. The person stops it there. Only the build ends. The agent and its other programs go on, and the row offers nothing more.

A request that comes too late changes nothing and says why:

| Answer | When |
|---|---|
| This call is no longer running. | The program is over |
| This call is already running in the background. | It was moved before |
| This call cannot be stopped or moved to the background on its own. | The call is not such a program |

The phone stops a program with a command of its own instead of an extra field on the command that stops a run. An older home ignores fields it does not know, so with the extra field it would have stopped the whole run.

For now only Attnx agents offer this. Chats with other agents work as before.
