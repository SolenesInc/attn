# An attn update no longer stops an automation that keeps one agent

An automation set to **Same agent** sends every run to one agent. An attn update renamed Claude's models in the automations, from `opus` to `claude-opus-5-6`, but not in the record of the run that began the thread. attn then saw two different agents' settings and refused every later run: "automation reviewer contract changed; refusing to reuse a session with stale instructions".

Two changes:

- A migration makes the same renames in the records of earlier runs, so those threads go on with their agent and seed.
- When a thread's settings do differ from the automation's, the next run starts a new agent on the same seed, as the guide says. Runs are no longer refused for this.

```mermaid
flowchart TD
  due[A run is due] --> same{Did the thread begin under<br/>the automation's settings?}
  same -->|yes| old[Same agent, same seed]
  same -->|no, before| refuse[Refused on every run<br/>until someone edits the automation]
  same -->|no, now| fresh[New agent, same seed]
```

The second change also covers a stop of attn in the middle of saving an edit, which left the thread in the same state.
