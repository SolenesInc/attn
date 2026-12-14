Settings now has a **Chat** section (behind `chat_agents_enabled`) that gathers everything about chats: what new chats start on (`new_chat_harness`, `new_chat_model`, `new_chat_effort`, picked in the shared route picker with the harness's reported default preselected), each chat harness's account on the home and on every reachable outpost (Sign in, Download, Update, Remove, Sign out, moved from Agents and models), and each machine's chat programs under Advanced.

Two wire-level changes come with it:
- `get_settings` takes `machine` and `request_id`. With a machine it runs on that machine, like `set_setting`'s `machine`, and answers `settings_read_result`. That is how Advanced reads and edits an outpost's `<harness>_chat_executable`.
- The settings snapshot names the harness new chats open on even when `new_chat_harness` is empty, so the app shows the daemon's choice instead of guessing from the catalog, which is sorted by id.

The app now keys chat accounts by harness (one account per harness per machine), so the per-provider plumbing in the app and the route picker is gone; Background agents keep their real provider rows.

![Settings → Chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fd50a99689452d1bcbcb1f576628e7cff202dfe2b6f6949724f715a6a59eef98.png)
![An outpost's harnesses](https://land-feed.caketroll.cloud/m/SolenesInc/attn/89d8b48ddce22009eb01f448474f9107b242d0fa697eeb59eb7fc3101ab3ccdd.png)
![Advanced, per machine](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c3337b5762b180871327047d14accfb85af4c509b4e76bed5cfc02a061df2070.png)
