A bot's routine now tells the bot something only when it decides to, and a bot can keep a turn that is of no use to you out of your chat.

A routine is a task that a bot runs on a schedule, in a separate session. Until now the last words of each run went to the bot's chat, and a run with nothing to tell had to answer with the exact text `NO_REPLY`. Agents forgot the text, or wrote a sentence around it, and you read messages that were not for you.

## A run reports with a tool

A run calls `routine_report` with what the bot should know. If it calls it twice, the last report counts. When the run ends, the report reaches the bot's chat as a note. A run that calls nothing tells the bot nothing, whatever it wrote.

```mermaid
sequenceDiagram
    participant R as Routine's run
    participant A as attn
    participant B as Bot's chat
    participant Y as You
    R->>A: routine_report("Lina needs an answer today")
    R->>A: the run ends
    A->>B: note with the report
    alt the note needs you
        B->>Y: the bot's words show when its turn ends
    else it needs nothing from you
        B->>A: turn_hide
        A-->>Y: nothing shows
    end
```

You still see every run on the routine's page. Look at the marks under Runs: a filled green mark is a run that reported, a hollow one is a run that told the bot nothing, with the first line of what it wrote, and a red cross is a run that failed.

![The Mail check routine's page with a failed, a quiet and a reported run](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ef84013d63d19ec5c1f3ce5d9087942c95f4edd7e50ed3ce72b436767b7dec50.png)

## A bot hides a turn

When a note from attn starts a turn in a bot's own chat, attn holds the bot's words until the turn ends. If the bot calls `turn_hide` in that turn, its words never show, on the desktop or on the phone. Cards and questions that wait for your approval still show. attn refuses the call in any other chat, and in a turn in which you wrote: what answers you is always shown.

Both chats below got a report from a routine. Argo, on the left, told the user that it is time to call Dana. Cent, on the right, was told to mention only renewals above 500 SEK, got a smaller one, and hid its turn.

![Argo's chat shows its message, and Cent's chat shows nothing after its routine ran](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ce1d909555e2a39cdd04a9fe5e46636444bbe4a8fce712680f2beac2ef5a0726.png)

Cent's chat on the phone, after the same turn:

![Cent's chat on the phone with no message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c7fc0197fa9d88c59af00946f2a093e0090c9a2f8b3669ae807af4bce0dc5c8c.png)

## Tried with real agents

We ran 48 turns, half on Opus and half on Sonnet, before landing. Each of the 24 runs with something to tell reported it, and the 8 with nothing to tell stayed quiet. Of 12 notes to a bot, the 6 that needed nothing were hidden and the 6 that needed the user were shown. The turns ran before bots were told to write seeds and agents as links, so the two texts together were not tried.

## A limit

A bot that already runs when attn updates keeps its old instructions for a while, and can write a plain `NO_REPLY` in its chat. For Codex and OpenCode, a restart does not bring the new instructions. No release has the old ones.
