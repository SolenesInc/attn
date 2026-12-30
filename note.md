Modules can now read any slice of a profile's garden, from both tile scripts and module programs.

A tile's `store.of("attn").read.seeds(ask)` accepts three new optional filters — `bed`, `plot`, and `tender` — on top of the existing `search`, `states`, `first`, and `after` fields. Each takes an exact id or `false` to match seeds without one (in no bed, in no plot, or with no current tender), refuses empty strings or other values, and combines additively with every other filter. The same six wire fields travel through the home daemon, the desktop app, the phone tile runtime, and the phone gateway.

Module programs read the garden by running `attn` (`--json`) instead of a program-protocol read channel. When the home or an outpost starts a program, it passes `ATTN_MODULE_PROFILE`, puts the active `attn` wrapper on `ATTN_WRAPPER_PATH` and first on `PATH`, strips session-scoped variables, and passes the daemon's routing environment through a shared helper used by both sessions and module programs.

```mermaid
flowchart LR
  Tile["Tile script (Luau)"] -->|"read.seeds({ bed, plot, tender })"| Desktop["Desktop app / Phone gateway"]
  Desktop -->|"GardenSearchMessage"| Search["Home daemon garden search"]
  Program["Module program (home or outpost)"] -->|"attn --profile $ATTN_MODULE_PROFILE seed ... --json"| CLI["Active attn CLI (routing env)"]
  CLI --> Search
```

Before moving any seeds, a test module tile in a two-profile isolated instance shows each filter (`bed`, `bed=false`, `plot`, `plot=false`, `tender`, `tender=false`), `read.seed`, and the module program's CLI counts for its own profile while ignoring a second profile's seeds:

![Module tile showing bed, plot, tender, and program CLI counts before updating a seed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e8aa50e94cf8d4f89ccf8d2f06ed49103e98fc35c2ca31ec7fc31d753ee96935.png)

After planting a child seed under the plot and clearing a seed's bed, the tile updates live without restarting, while the second profile stays isolated:

![Module tile after planting a child seed and clearing a bed, updated live](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c328c4b8ec3f19b8d5baf03206e76cdf8b399c85fa137273aa3d5f9691cbbbd0.png)
