# SDK parity: refused claims, startup hooks and call order

attn talks to Claude Code through its own Go copy of Anthropic's Agent SDK. Parity tests hold that copy to what the real SDK does. An earlier run of scenarios that nobody had recorded showed three places where the copy, or its tests, fell short. No chat or model call in attn hit any of them.

## A refused claim now ends

A "spare" is a Claude Code process started ahead of time. A claim gives it a folder, a model and a prompt. When Claude Code refused a claim that carried settings, the copy dropped the prompt but kept the process's input open, so the process and the query ran on forever. Now it does what the SDK does:

```mermaid
flowchart TD
  C[claim] --> S{claim_session refused?}
  S -- yes --> E[reject at once, end stdin]
  S -- no --> O{settings refused?}
  O -- yes --> X[reject with the session's data, close the query]
  O -- no --> M{model or thinking refused?}
  M -- yes --> R[reject with the session's data, the session runs on]
  M -- no --> K[claimed]
```

attn's own spare, which answers one-shot model calls, is unchanged. A stack test now also covers a spare that refuses its claim: the call still runs on a freshly started Claude.

## Which hooks hold the 60 s start limit

The SDK stops the start limit's clock while a `SessionStart` or a `Setup` hook runs. The copy knew only `SessionStart`. Of the 35 hook events the SDK declares, no other one counts.

## The order in which overlapping calls settle

The test driver writes the results of overlapping calls in the order they were made, so a wrong order in the copy could not show. The kernel replay, which steps the core without goroutines, now compares that order with the SDK's recording. With a deliberate swap in the copy, the old replay still passed and the new check failed.

`docs/internal/sdk-parity.md` also says now where the known differences that attn does not reach are listed.

Nine new scenarios are recorded, ten identical runs each.
