The Machines tile now shows what made each machine busy over the last minutes, and up to an hour back, not only what it uses now. Each machine is a channel as wide as its cores, and every agent on it is a stream in that channel. A full channel is a full machine. The switch at the top right shows memory the same way.

Before, a table of machines above a list of agents:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/31b09406ffab31ee5481d1c6c68862034dd385b9494c6d5fd1c8f2acb98eca66.png)

After, with the same machines and agents. Look at the color: a stream takes the color of the work its agent belongs to, so work spread over several machines has one color on all of them. The machines keep their order while their load changes.

![After](https://land-feed.caketroll.cloud/m/SolenesInc/attn/84d700cb0c3ba068d59fc2b41d0e2b61900d76df3c4fa8d7d788c4fdfbdb3b05.png)

Point at the river to read what a machine used at that moment. Press an agent's name to keep only that agent and its processes. The left arrow goes back in time, and **Back to now** returns:

![The river, live](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c9c159eef0226bf1c35f37861f6e35b3b1e6e11c5dcd440709a53c0dcc852d91.gif)

The process list is still there, under the river, or beside it when the tile is wide. You can still type to find a process and stop it. The list always shows what runs now, also while the river stands in the past, because machines record how much each agent used and not each process.

## How it works

Each machine's daemon measures every 10 seconds how much CPU and memory each agent uses, and keeps the last hour in memory. The app asks for that recording on the two-second reading it already takes, so an open tile starts no timer of its own.

```mermaid
flowchart LR
  subgraph M[Each machine]
    P[Processes] -->|every 10 s, per agent| H[Last hour, in memory]
  end
  H --> D[Your daemon]
  P -->|now, per process| D
  D -->|with the tile's 2 s reading| A[App]
  A --> R[River: agents over time]
  A --> L[List: processes now]
```

The river moves only when a new answer arrives. We chose not to make it flow between answers, because that would repaint the window all the time. While you stand in the past, it draws nothing until something you look at changes.

An agent that sits idle gets no color while others wait for one. It still has its stream and its name.

## What it costs

The tile open for 60 seconds with one Linux machine in it, the old build and the new one measured right after each other on a busy computer:

| | Old tile | New tile |
| --- | --- | --- |
| Frames drawn | 107 | 103 |
| Middle frame | 7.6 ms | 3.5 ms |
| Slow frame (95th percentile) | 33 ms | 18.7 ms |

Most of these frames are the blinking cursor in the search field. When it rests, the new tile draws about once a second, only when an answer arrives.

A machine that started attn a moment ago shows "not recorded" for the time before that, because the recording lives in its daemon's memory.
