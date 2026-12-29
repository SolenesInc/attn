# Surface backgrounded ACP commands in chat live card and attribute chat processes in Machines

## 1. Backgrounded ACP commands in the chat live card

ACP harnesses such as `agy` can background a long-running command (for example `land`) while keeping `session/prompt` open and continuing with follow-up calls, reasoning, or assistant text. Because ACP did not populate `ChatState.background` and the desktop live card collapsed a single background item behind `"1 in the background >"` while working, the running command disappeared from view once the turn moved past it.

In the bottom live card below, the single background command now stays visible inline beneath `Working for ...` (`1 in the background`, start time, and command summary), without duplicating into `live_calls`:

![Chat live card with a single background command shown inline beneath Working](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d9b5bc227fbaf5ae5eac14df1994ab6c8ba75d8521a430c4fb7f8e88d6841b9f.png)

- `chat::Tail` tracks entry order (`last_end` from `chat.log().last_end()`, `moved_on` advancing only on `Assistant`/`Reasoning` so parallel calls stay foreground, and `call_order`) and reports running background calls (`!call.task.is_empty()` or started before `moved_on` in an open turn) via `acp::Handler::read` -> `st.set_background(...)`.
- `ChatBackgroundTask` gains an optional `call` row id projected by `timeline::source` (matching `entry.id == task.id || call.task == task.id`), so `native/crates/attn-app` skips already-backgrounded calls in `LiveCalls::of` and `folds_into_live_line` uniformly across Claude Code, ACP, and `attnx`.
- `state_line::background` renders a single background task inline both while idle and beside the working line (no list toggle for 1 item; 2+ tasks keep the expandable list).

## 2. Chat agent and harness-host process attribution in Machines

`Daemon::process_roots` previously included only `attnd`, module programs, and PTY workers/shells. Chat agents running under `attn-pty-host --harness-host` (and all commands they spawn) therefore rolled up into `attn` before a daemon restart and fell into unowned (`Not started by attn`) once `harness-host` reparented to PID 1 after a restart.

The diagram below shows how chat processes move from `attn` / unowned to their chat session (with `harness-host` attributed to `attn` even after restart):

```mermaid
flowchart LR
    subgraph Before
        H1["attn-pty-host --harness-host<br/>(PPID=attnd or PPID=1 after restart)"]
        A1["chat agent + child commands"]
        H1 --> A1
        A1 -->|"before restart"| X1["owner: attn"]
        A1 -->|"after restart"| X2["Not started by attn"]
    end
    subgraph After
        H2["attn-pty-host --harness-host<br/>(chat_host_pids from running_agents)"]
        A2["chat agent<br/>(ProcessTracker + journal s-line on recovery)"]
        C2["descendants (bash, land, cargo, codex app-server)"]
        H2 --> A2 --> C2
        H2 --> O1["owner: attn"]
        A2 --> O2["owner: session (profile-isolated)"]
        C2 --> O2
    end
```

- `Chat::start_agent` retains the spawned `pid`, and `Agent::read_pid` reads line 1 (`s <ms> <pid>`) of the agent journal during daemon restart recovery.
- `Chat::follow` registers `(session, pid, host_pid)` through `chat::ProcessTracker` with an RAII guard dropped when `Chat::watch` ends.
- `Daemon::process_roots` adds `chat_host_pids()` under `attn` and `chat_agent_pids()` through shared `session_owner`, covering both `machine_processes` (`attn machine ps`) and `machine_load` (Machines river) with profile isolation locally and on remote outposts.
