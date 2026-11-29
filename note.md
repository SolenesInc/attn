The home daemon now serves brout's API, `POST /v1/systemone` and `GET /v1/models`, on loopback at `brout.listen` (`127.0.0.1:7979` by default, `off` to stop) while the home has a TypeSafe key. Other programs on the home machine can then use brout with that key and run nothing of their own. `attn settings get brout.state` says whether it serves, and why not. [Using brout](docs/guide/reference/using-brout.md) covers setup.

Test daemons take `127.0.0.1:0` through `ATTN_BROUT_LISTEN`, which testworld sets, so no test binds 7979 on a developer's machine.
