# Telemetry

Usage analytics is a record of how attn is used. The user can read every record on their machine and choose to share the records with attn's maintainers. Usage analytics and sharing are both off until someone turns them on.

- **People:**
  - `ui.openSettings` opens Settings, and `settings.nav.analytics` opens **Settings → Analytics**. The "Usage analytics" switch at the top turns recording on and off. The palette has the same switch and lists it only once you type a search that matches it.
  - The page lists the records by stream. `bus` holds attn's own events, `app` holds what the user does in the app, and `cli` holds the outcome of each `attn` command. `sample` holds each start of the daemon and samples of the memory and CPU time that attn uses, and `run` holds agent runs.
  - Beside the list, a panel shows the selected record as attn stores it. Each action on the lists has a key, and the bottom of the page names those keys.
  - [vents.md](vents.md) describes the Vents list on the same page.
  - "Machine settings" on the page holds the switch for sharing, "Forget this install", and "Clear the local record".
  - In a shell, `attn settings set` turns `analytics.enabled` and `analytics.sharing_enabled` on and off.
- **Agents:**
  - `attn guide telemetry` explains what attn records, sends, and leaves out. In attn's tools, `guide({topic: "telemetry"})` does the same.
  - During onboarding, the chief offers usage analytics, sharing, and vents ([crew.md](crew.md)). The chief's instructions tell it to use `attn settings set` to turn on only what the user agrees to.
- **Triggers:**
  - While usage analytics is on, attn records its events, the user's actions in the app, each `attn` command, each agent run, and each start of the daemon as they happen. Every 20 minutes while usage analytics is on, attn also records one sample of its memory and CPU time.
  - While both usage analytics and sharing are on, attn uploads the records every 5 minutes. attn also uploads once as soon as both settings are on.
  - An hourly job deletes records older than 7 days. While sharing is on, the job keeps an unsent record for up to 30 days.

## Differs

- **What a record holds:** numbers and yes-or-no values stay as they are. An id becomes a hash, and the same id has the same hash in every record. Other text becomes its length, such as `{"s": 24}`, unless attn knows that the text comes from a fixed set, such as a harness or a model. A `vent` record is the exception, because it holds the whole text of the vent ([vents.md](vents.md)).
- **What is never recorded:** attn makes no record of vents that the user neither sent nor queued to send, or of a change in a session's cost. A session's tokens and cost are in its `run` records instead. attn also never records or sends the files that the app writes when it crashes.
- **Runs:** attn records an agent run only when usage analytics was on from the start of the run to its end. When attn cannot read the harness's transcript, the run's record says `"usage": "unavailable"` and has no tokens. The `run` list also holds a record of each model call that attn makes ([model-calls.md](model-calls.md)) and of each verdict about whether an agent needs the user ([queue-flow.md](queue-flow.md)).
- **Uploads:** one upload carries at most 5,000 records, all written by the same build. If the service refuses an upload and names a time to wait, attn waits that long before it tries again. Turning sharing off and on again ends the wait.
- **Clear the local record:** clearing deletes the records on this machine and on its outposts, but not what the service holds. After clearing, attn no longer knows that it has sent anything. Until attn has sent something again, attn does not offer "Delete from server" when the user turns sharing off, but "Forget this install" still deletes what the service holds.
- **Forget this install:** besides deleting what the service holds, forgetting deletes the local records that were not sent yet, except vents. Records that were sent stay in the lists. Later records use new hashes, so they cannot be matched with earlier records. An outpost deletes its own records when it learns that the user forgot the install.
- **Profiles:** the settings and the records belong to the whole install, so the lists show the records of every profile. Only vents are kept apart by profile, and clearing the local record also deletes the dismissed vents of the current profile.
- **Outposts:** an outpost follows the home's settings and keeps its own records. The outpost sends its records to the home every 5 minutes, and only the home uploads. A record from an outpost carries the outpost's hash at the end of its stream name, such as `bus_m9c1e04b7aa21`, and the page shows the record in that stream's list. An outpost that cannot reach the home keeps recording, even after the user turns usage analytics off. When the outpost reconnects after the user turned usage analytics off, the outpost deletes those records and the home refuses them.
- **Restart:** the records, the hashes, and the install's token stay in the data folder, so all of them survive a daemon restart.
- **Linux:** a `sample` record has the memory of attn's processes but no `footprint_bytes`, which only macOS measures.

## Traps

- Known fault: the panel shows a record's JSON on one line that runs past the right edge of the dialog, however wide the window is. Read the whole record from the accessibility tree at `settings.analytics.record.raw`, or copy it with `c`.
- A named instance uploads to `http://127.0.0.1:1`, where nothing listens, and the page says so while sharing is on. Never set `ATTN_ANALYTICS_INGEST_URL` to the address of the real service. To see an upload, start the daemon with `ATTN_ANALYTICS_INGEST_URL` set to a stand-in, as the checks do.
- An instance on a copy of production data keeps the production settings, so sharing may be on from the start. The instance still uploads nowhere unless `ATTN_ANALYTICS_INGEST_URL` is set.
- A list and the figures above it do not update as new records arrive, so press `r` to refresh them.
- The Analytics page returns to the Vents list each time you open it.
- Neighboring records with the same name in the same second share one row, such as `doc ×3`, so a command that you run twice may show as one row.
- The `cli` list fills up while an agent works because the list also holds the hooks that the harness runs, such as `_hook-state`.
- When you run a command in a shell with `--session`, attn records the command as run by a person. Use a mock agent to get a record of an agent's command.
- After an upload, the page can still show a few records as waiting. One reason is that the command that turned sharing on is recorded after the upload starts. Records from another build also wait for the next upload, and attn counts the time before the app connects to a new daemon as another build.
- Record ids start again at 1 after you clear the local record, so an id that you noted earlier no longer marks a point in time.

## By hand

- **A resource sample:** this check needs usage analytics on for 20 minutes with the app open. The `sample` list then holds a `process` record. That record's `processes` name `daemon`, `pty_host`, and `app`, and the `app` entry has `performance` with `cpu_ms` and `frames_drawn`. Leave the app alone until the next sample, where `frames_drawn` is 0 or close to 0.
- **Memory of browser tiles:** this check needs a Mac, an open browser tile, and an app that launchd started, because macOS does not tie the browser processes to an app from `bridge --launch`. The next `process` record includes `webkit_content` and `webkit_gpu`. Their `footprint_bytes` are within a few percent of what `footprint <pid>` prints.
- **Copying a record:** run this check only on a display of your own, because on a shared Mac the clipboard belongs to the user. Press `c` on a record. The page says "Copied the record JSON.", and the clipboard holds that record, or every record of a row that stands for several.
- **A restart of the machine:** this check needs a machine that you may restart. After you restart the machine, the next `daemon_start` record in the `sample` list has `"previous_end": "machine_restarted"`.
- **Records from an outpost:** this check needs a second machine enrolled as an outpost ([outposts.md](outposts.md)). Turn usage analytics on and run an agent on the outpost. Within 5 minutes, the home lists the agent's records under a stream name that ends in the outpost's hash. While the outpost is unreachable, the page names the outpost above the lists.
- **An upload to the real service's code:** this check needs Docker and a local attn-ingest, which `docs/internal/attn-ingest.md` describes. Start the daemon with `ATTN_ANALYTICS_INGEST_URL=http://127.0.0.1:8080` and turn sharing on. The `events` table then holds the records under the `install_id` in the instance's `analytics-token` file.
- **Deleting old records:** this check needs an instance that has recorded for more than 7 days with sharing off. Within an hour after a record is 7 days old, the record is gone from the lists.
