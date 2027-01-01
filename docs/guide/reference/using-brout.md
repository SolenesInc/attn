# Using brout

[brout](https://github.com/victorarias/brout) routes decision questions to the
models you list: TypeSafe's System One models, OpenAI's, or any other
provider that speaks System One or OpenAI's decisions API. Attn carries brout's gateway inside
its daemon, so you install and run nothing else. You keep one brout document at
your home: its providers and its routing list, the same `config.toml` a brout
you run reads. While the routing list has an entry, two things use it:

- While `attention_supervisor` is on, the [attention supervisor](queue.md)
  asks the routing list's models about an agent before it asks your harness's
  `standard` tier model.
- Other programs on any of your Attn machines send System One requests to
  Attn, the way they would to a brout you run yourself.

Applying a document with a routing entry is your consent to send its models
what Attn knows of each agent the supervisor judges while it is on, with at
most 4,000 characters of the agent's last message.
[Telemetry](telemetry.md) lists what the supervisor records.

## Set up

Manage your brout document from any of your machines in **Settings →
Decision**. When the attention supervisor switch at the top of the page
is off, the page is read-only, though `attn brout apply` still works
from a terminal. When the switch is on, you can edit and test the
document on the page:

- **Add provider** opens an editor for its name, protocol, base URL, API key,
  and headers. A key or header value that is set shows as set, never its
  value, and stays as it is unless you paste a new one. When you change a
  provider's name, protocol, or base URL, the editor asks for its secrets
  again.
- Under **Routing** (shown once you add a provider or model), move each model
  up or down, remove it, or add one in **Add model** as `<provider>/<model>`.
  Removing a provider also removes the routing entries that use it, after you
  confirm.
- After each change, and when you press **Test all**, each routing entry
  shows whether its model answered and how long it took.
- **Import config.toml…**, in **Providers** on an empty page, applies a brout
  `config.toml` as `attn brout apply` does.

**Status**, below **Providers**, shows **Decides with** only while the routing
list is empty: the supervisor then uses the agent's `standard` tier model
(configured in **Settings → Models**). Once **Routing** has entries, its first
row is the model the supervisor tries first. **This machine** in **Status**
shows the address Attn serves the local API on, or why it does not serve. It
stays hidden while the routing list is empty and that is the reason the API is
off.

From a terminal, write the document as brout's `config.toml` and apply it on
any of your machines:

```toml
routing = ["typesafe/jev-latest"]

[providers.typesafe]
api_key = "ts-..."
```

```sh
attn brout apply config.toml
```

`attn brout apply -` reads the document from stdin. The next decision uses
it, with no restart. Attn checks the whole document first and refuses it with
the field at fault, such as a routing entry that points to no provider, and then
keeps the one it had. Applying sends no request to any model:

```sh
attn brout test                       # one small question to each routing entry
attn brout test typesafe/jev-latest   # or to one model
```

Each line says the model answered `200` and how long it took, or the
provider's status and error.

The routing list is in the order Attn tries the models, each named
`<provider>/<model>`. brout knows the providers `typesafe`, `subq` and
`openai`. Any other provider needs `protocol = "systemone"` and its
`base_url`, or `protocol = "openai"`. A provider's section also takes
`api_key` and `headers`, as brout's reference describes. `listen` and `[log]` belong to
`brout serve`: `attn brout apply` leaves them out and says so. Attn keeps
every key and header value itself, so `api_key_env` and `headers_env` are
refused.

## Secrets

Attn keeps the document's keys and header values together in your home
machine's keychain when it finds one, and in attn's database otherwise. They
stay at the home, also when you apply from an outpost. Nothing shows them:

- `attn brout show` prints the document with `true` in place of each key and
  header value that is set. Edit that output and apply it again: a `true`
  keeps the stored value, unless you changed its provider's `base_url` or
  `protocol`, which Attn refuses, so a key never goes to a server it was not
  given for.
- `attn settings get brout.secrets` prints `set (keychain)` or
  `set (attn database)`, and `brout.config` holds the document as JSON with
  `true` for each secret. `attn settings set` refuses both:
  `attn brout apply` sets them.

A macOS keychain item holds at most 2,991 bytes, so Attn refuses a document
whose keys and header values, written as JSON, take more on any home.

A home that had a TypeSafe key in `brout.typesafe_key` starts on a document
with that key and `routing = ["typesafe/jev-latest"]`, and the old setting
is gone.

## Watch the supervisor

The supervisor gives the routing list 5 seconds in all, and each model at most
4 seconds of it. `attn debug attention --since 1d` prints each verdict with
the decider that gave it, how long it took and, when no routing model gave an
answer, the fallback and why. A verdict from a routing model shows the decider as
`brout/`, the provider and the model, such as `brout/typesafe/jev-1.14.0`.
`attn state explain <agent>` shows the latest verdict on one agent.

## Use brout from other programs

While the home's routing list has an entry, the daemon on each of your Attn
machines serves brout's API at `http://127.0.0.1:7979`: `POST /v1/systemone`
and `GET /v1/models`. It is the same API a brout you run serves, and it
answers with your home's document, so your programs need no key of their own.
On an outpost, Attn sends each request to the home over the outpost's bridge,
and the keys stay on the home. While an outpost can't reach its home, it
answers `503` with brout's `unavailable` error, which mentions the home. The
TypeSafe SDKs reach it with:

```sh
export TYPESAFE_BASE_URL=http://127.0.0.1:7979
```

Set the SDK's model to `auto`. The SDK asks for an API key string, and any
placeholder works, because Attn ignores the one a request carries.

The API has no authentication, so Attn serves it only on a loopback address.
Attn keeps no log of the requests it serves.

`attn settings get brout.state` prints whether the API is up on your machine:

- `serving 127.0.0.1:7979` on the home, and
  `serving 127.0.0.1:7979, forwarding to <home>` on an outpost.
- `off:` and the reason otherwise, such as `off: no routing entry`
  (`no routing entry at <home>` on an outpost), `off: brout.listen is off`,
  or the error from a port another program holds:
  `off: listen tcp 127.0.0.1:7979: bind: address already in use`.

In **Settings → Decision**, the **This machine** row under **Status** shows the
same `serving …` line while the API is up. When the API is off, it shows
`Local API off (brout.listen is off)` if `brout.listen` is `off`, shows
`Not serving — <reason>` for an error such as a port in use, and hides the row
while the routing list is empty and that is the reason.

## Manage the document and the address

- To stop every call to the routing models, apply a document with
  `routing = []`. The supervisor then uses your harness's model alone, and the
  API stops serving on every machine. Leave out a provider's `api_key` and
  `headers` to remove its secrets too.
- When a brout you run already holds port 7979, set `brout.listen` to
  another loopback address and port, such as `127.0.0.1:7980`, or to `off`.
  An empty `brout.listen` goes back to `127.0.0.1:7979`. `brout.listen` is
  a setting of each machine, so it stays when the home moves.
- After [`attn home move`](remote-home.md), the new home decides with the
  document and its secrets and serves the API, and the old home, now an
  outpost, forwards to it. You set nothing up again.
