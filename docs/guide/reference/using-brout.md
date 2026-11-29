# Using brout

[brout](https://github.com/victorarias/brout) routes decision questions to
TypeSafe's System One models. Attn carries brout's routing code inside its
daemon, so you install and run nothing else. Give Attn a TypeSafe key once, at
your home, and two things use it:

- While `attention_supervisor` is on, the [attention supervisor](queue.md)
  asks TypeSafe about an agent before it asks your harness's small model.
- Other programs on any of your Attn machines send System One requests to
  Attn, the way they would to a brout you run yourself.

Setting the key is your consent to send TypeSafe what Attn knows of each agent
the supervisor judges while it is on, with at most 4,000 characters of the
agent's last message. [Telemetry](telemetry.md) lists what the supervisor records.

## Set up

Open **Settings → Experimental**, paste the key in **TypeSafe key** under
Attention supervisor, and press **Save**. From a terminal on any of your
machines, pipe it to `attn settings set` instead:

```sh
printf %s "$TYPESAFE_API_KEY" | attn settings set brout.typesafe_key -
```

Attn sends TypeSafe one test request first. If TypeSafe refuses the key or
gives no answer within 5 seconds, the set fails with TypeSafe's error, shown
under the field, and Attn keeps the key it had. Attn keeps the key in your home
machine's keychain when it finds one, and in attn's database otherwise. Nothing
shows the key itself: Settings says under the field where Attn keeps it, and
`attn settings get brout.typesafe_key`, on the home and on outposts, prints
`set (keychain)` or `set (attn database)`.

## Watch the supervisor

`attn debug attention --since 1d` prints each verdict with the decider that
gave it, how long it took and, when TypeSafe gave no answer, the fallback and
why. A verdict from TypeSafe names the decider `brout/` and the model, such as
`brout/typesafe/jev-1.14.0`. `attn state explain <agent>` shows the latest
verdict on one agent.

## Use brout from other programs

While the home has a key, the daemon on each of your Attn machines serves
brout's API at `http://127.0.0.1:7979`: `POST /v1/systemone` and
`GET /v1/models`. It is the same API a brout you run serves, and it answers
with your home's key, so your programs need no key of their own. On an
outpost, Attn sends each request to the home over the outpost's bridge, and
the key stays on the home. While an outpost can't reach its home, it answers
`503` with brout's `unavailable` error, which names the home. The TypeSafe
SDKs reach it with:

```sh
export TYPESAFE_BASE_URL=http://127.0.0.1:7979
```

Set the SDK's model to `auto`. The SDK asks for an API key string, and any
placeholder works, because Attn ignores the one a request carries.

The API has no authentication, so Attn serves it only on a loopback address.
Attn keeps no log of the requests it serves.

`attn settings get brout.state`, and the line under the key's field in
**Settings → Experimental**, say whether the API is up on your machine:

- `serving 127.0.0.1:7979` on the home, and
  `serving 127.0.0.1:7979, forwarding to <home>` on an outpost.
- `off:` and the reason otherwise, such as `off: brout.typesafe_key is empty`
  (`is empty at <home>` on an outpost), `off: brout.listen is off`, or the
  error from a port another program holds:
  `off: listen tcp 127.0.0.1:7979: bind: address already in use`.

## Manage the key and the address

- To stop every call to TypeSafe, clear the key: press **Clear** beside the
  key's field, or run `attn settings set brout.typesafe_key ""`. The
  supervisor then uses your harness's model alone, and the API stops serving
  on every machine.
- When a brout you run already holds port 7979, set `brout.listen` to
  another loopback address and port, such as `127.0.0.1:7980`, or to `off`.
  An empty `brout.listen` goes back to `127.0.0.1:7979`. `brout.listen` is
  a setting of each machine, so it stays when the home moves.
- After [`attn home move`](remote-home.md), the new home decides with the key
  and serves the API, and the old home, now an outpost, forwards to it. You
  set nothing up again.
