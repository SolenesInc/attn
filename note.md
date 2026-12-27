attn now tells you that a message to Attnx cannot be answered before it takes the message. If the chat has no model, the key is missing or refused, the ChatGPT sign-in has ended, the model is gone, or OpenCode Go is at its limit, your words stay in the box and attn says what is wrong. Until now the message went in, the agent started, and the run failed. This holds for the app, the phone, a delegation, a bot, a routine and an agent's message. Everything here is behind the experimental Attnx setting, which is off by default.

At the limit you can still send one message anyway, because OpenCode can take it from your balance.

**A key is checked before it is saved.** attn asks the provider for a free list, or for OpenCode's usage, and saves the key only when the provider knows it:

```text
$ echo sk-wrong | attn settings set attnx.openai_key -
settings set: daemon error: OpenAI refused this key: Invalid credential. Nothing is saved.

$ echo … | attn settings set attnx.opencode_key -
attnx.opencode_key = set (keychain)
settings: OpenCode accepted the key. It has a Go plan.
```

An OpenCode key is new here. It pays from a Go plan or from a balance, and the two offer different models, so attn asks which one the key has.

**`attn connections` lists who pays, for each agent and machine:**

```text
$ attn connections
AGENT        PROVIDER     MACHINE  STATE          PAYER
attnx        OpenAI       oma      connected      OpenAI key
attnx        Anthropic    oma      none           —
attnx        OpenCode     oma      connected      OpenCode Go
Claude Code  Claude Code  oma      ready          —
OpenCode     OpenCode     oma      unconfirmed    —
```

How a message gets its answer or its refusal:

```mermaid
flowchart LR
  words[Your message] --> gate{Can the picked model answer?}
  known[(What attn knows of this machine: keys, sign-in, models, limits)] --> gate
  gate -- no --> back[Refused with the reason. Attnx does not start]
  gate -- yes --> attnx[Attnx runs]
  attnx -- "key refused, or limit until 18:30" --> known
  provider[Providers] -- "at the start, every 12 hours, after a key change, when a list opens" --> known
```

The check reads only what attn already knows, so it never makes a message wait for the network. When attn's picture is old, the run itself corrects it: a provider that refuses a key or reports a limit during a run changes what the next message hears.

Each machine has its own picture. An outpost can run on a ChatGPT plan while your computer runs on a key.

A key that you change while a command still runs in the background does not disturb that chat. The chat keeps the process it has, with the old key, and takes the new key once the command ends.

Two limits. OpenCode does not say whether a balance has credit, so attn learns that only from an answer. And a restricted OpenAI key that may not list models is saved, because it can still run them; attn says so.

The app has no new screens yet. The next step gives the model picker and Settings a way to connect a provider and shows who pays.
