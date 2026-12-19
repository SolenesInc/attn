# Lifecycle

How the SDK at the pin (0.3.353, CLI 2.1.353) ends a CLI process. Each statement cites the scenario that shows it. A `timing` scenario's lifecycle times compare within the window below: the spread of 20 reference runs, doubled, from the fastest run minus half the spread to the slowest plus half.

## Close and abort end stdin, then signal after a grace

- `close()` ends stdin first. If the CLI still runs 2,000 ms later, the SDK sends SIGTERM. If it still runs 5,000 ms after that, the SDK kills it with SIGKILL. (`lifecycle/close-stubborn-cli`)
- Aborting the query's controller does the same, but sends SIGTERM twice, 0.07 to 0.19 ms apart. The port sends it once (the `double-sigterm` deviation). (`lifecycle/abort-stubborn-cli`)

Both scenarios run the scripted CLI, which ignores stdin end and SIGTERM, so every step of the sequence shows.

| Delay | Scenario | 20 runs | Spread | Window |
| --- | --- | --- | --- | --- |
| stdin end to SIGTERM | `lifecycle/close-stubborn-cli` | 2,001.3 to 2,013.4 ms | 12.2 ms | 1,995.2 to 2,019.5 ms |
| SIGTERM to death | `lifecycle/close-stubborn-cli` | 4,999.9 to 5,011.7 ms | 11.8 ms | 4,994.0 to 5,017.7 ms |
| stdin end to the first SIGTERM | `lifecycle/abort-stubborn-cli` | 2,000.8 to 2,002.2 ms | 1.4 ms | 2,000.1 to 2,002.9 ms |
| the first SIGTERM to death | `lifecycle/abort-stubborn-cli` | 5,001.1 to 5,006.6 ms | 5.5 ms | 4,998.3 to 5,009.3 ms |

Receipt: `go run ./scripts/sdk-parity timings --runs 20 <scenario>` on ai-sandbox (Linux), 2026-12-19. The raw samples are on seed s-7amjzt.
