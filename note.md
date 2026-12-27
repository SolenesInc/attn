# What you type or fold in Sessions shows on every client

A search typed in Sessions on one computer now shows on your other ones too, and so do folded groups and the role filter. All of it is still there after the home restarts. Before, each app window or machine kept its own.

Two apps were open on one home. One typed "qua", the other added "r", and then the home restarted. The first app, after the restart, still shows "quar" and the one matching agent:

![Sessions with the search "quar" after a restart of the home](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c44540b762f6dd8b148d64f23c36d12ee1cea3bd69f8b4e8b08a012175ce3c37.png)

Then the second app cleared the search and folded the group, and the home restarted again. The first app still shows it folded:

![Sessions with its group folded after a restart of the home](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7abcead7f4489e9cfb01d6e024a3cb3c6600045e15b202c16676d7c211df7c2f.png)

## Why

A module could keep data in three places: at the home, in one app window, or on one machine. The last two never reached another client. Now there is one place, and a module only says whether the home also saves the data to disk.

```mermaid
flowchart LR
  subgraph Before
    W1[App window] --- D1[(window data)]
    M1[Machine] --- D2[(machine data)]
    H1[Home] --- D3[(home data)]
  end
  subgraph Now
    A[App on one computer] <--> H[Home]
    B[App on another] <--> H
    P[Phone] <--> H
    H --- D[(module data, in memory or saved)]
  end
```

## For people who write modules

`in` is no longer a key of a data table. The refusal of any unknown key now names its table, and the keys that are valid there:

```text
module.toml: unknown key "in" in [data.filter] (valid: saved, allow)
```

`attn module show` now says in words how long data lasts and who can use it:

```text
data:
  inbox: cleared on home restart; a person can write it
  kept: saved across home restarts; a person or an agent can write it
  fetched: cleared on home restart; only the module's programs can write it
```

State that belongs to one drawing of a screen, such as which menu is open, goes in a local variable of the script. The guide's example shows how.

## What to know

- Nothing is copied from the old places. The search, folds and role filter start fresh once.
- A write now goes to the home and back. While one is on its way, Sessions does not let older text from the home replace newer letters.
- The phone's API keeps its old field for this data, marked as retired, because that API only grows. No home sends it.
- "Open instructions", "Open profile" and "Open routine" on a bot's change card now turn the bot's page to that tab, also when the page is already open.
