Two flakes on main fixed at their cause.

- **Opened files appear in recents as soon as their tile shows.** The daemon now records a file's activity before it publishes the tile. Before, an app that saw the tile and asked for recents straight away could get a list without the file. This was the outpost recents flake.
- **The agy chat-stop test waits for the stopped turn to end before it sends.** Session state reaches the app through bus projections, which lag the `chat_result` a command answers with. The test sent its next words while the stop was still in flight, so it could read the stopped turn's `working` and `idle` as the new turn.

Trade-off: if the tile then fails to open (a profile with no current desktop), the file is still listed in recents, and a sent file is counted twice there.
