# Diagnostics and repair

Diagnostics and repair let you find out why attn misbehaves and fix it. A maintainer checks an instance with preflight, reads the daemon log and the app's terminal logs, watches the event bus and background tasks, and restores the database from a backup. A user whose terminal is stuck saves a diagnostic report and hands that file to a maintainer.

- **People:**
  - **Diagnostic report:** the palette command "Create diagnostic report" opens a dialog. Pressing "Save report" writes one file to Downloads and shows that file in the file manager. When the app cannot write to Downloads, or the machine has no Downloads folder, the system's save dialog asks where to put the report, and canceling that dialog shows why Downloads did not work. The tile that had keyboard focus is already checked, and the report holds the recent output of each checked tile.
  - **Settings → Event bus** shows how large the event log is, which kinds of facts fill the log, and each durable consumer with a button to disable or enable that consumer.
  - **Settings → Task runner** lists background tasks, with the latest change first. A failed or dead task shows its error and a Retry button.
  - **A failed upgrade of the database:** when the daemon cannot open or upgrade its database at startup, the app opens on a screen with the facts and a button that copies them.
  - **Their own shell:** people run `attn preflight`, `attn debug`, `attn bus`, and `attn db restore`, none of which need a session. When typing stops working, `attn debug input --tail 0` and the diagnostic report are the first things to collect.
- **Agents:** agents can run the same commands, though no prompt from attn names them.
- **Triggers:**
  - The home's daemon backs up its database at startup and every 6 hours after that. The daemon also takes a snapshot before each migration.
  - While the user types, the app records how a terminal handled a typed key at most once every 30 seconds for each terminal. If the terminal refuses the key, has stopped, or is gone, the app records that at once, unless it recorded the same for that terminal in the last 30 seconds. `attn debug input` prints these records.
  - The app records an incident when a key waits 250 milliseconds or more before the app handles it, or when a write to the daemon takes 250 milliseconds or more, fails, or gets no answer for 5 seconds. `attn debug incidents` prints these records.
  - When the app panics, it writes a crash file beside its other logs. The file holds the message, the place in the code, and a backtrace, and only the user can read the file.
  - A notification warns when an enabled consumer has held the event log open for longer than an hour. Another notification warns when a background task has used up its attempts.

## Differs

- **What a restore changes:** `attn db restore` restores the newest rotating backup, or a specific snapshot whose path you give, such as one from before a migration. Everything since that backup is gone, and the daemon ends the terminals of sessions that started after that backup. The replaced database stays beside the restored database as `home.db.pre-restore-<time>`. Chats come back with the database when the backup includes a copy of them, and stay as they are when the backup has none.
- **How much is kept:** attn keeps the newest 12 rotating backups and, separately, the newest 5 snapshots from before a migration. When the daemon log passes 20 MB, the daemon cuts the log to the last 5 MB. The app keeps the newest 10 crash files, plus 5 more for panics that the app survived.
- **Panics that the app survived:** a crash file begins with `crash-`. When the app is still running 10 seconds later, or quits normally, the file is renamed to begin with `survived-`.
- **Which facts leave the event log:** a trim removes facts that are older than 30 days and that every enabled consumer has read. For a few kinds of facts, such as title and document changes, a trim also removes each fact that a later one replaces, whatever its age, once every enabled consumer has read it. The daemon trims the event log every hour, and `attn bus trim` trims it at once. A disabled consumer does not keep facts in the log.
- **Restart:** a disabled consumer stays disabled when the daemon restarts.
- **Outposts:** `attn debug`, `attn bus`, and `attn db` act on the machine where they run, so on an outpost they read and change the outpost's own log, event bus, and database.
- **Profiles:** the logs, the event bus, and the backups cover every profile. Settings → Task runner lists the selected profile's tasks along with tasks that belong to no profile.
- **Privacy:** outside the output of the checked tiles, a diagnostic report holds no typed text and leaves out the daemon log, the incident log, and the crash files. It does carry the app's records of handled keys, which say only that a key was text, a modifier, Enter, Escape, or another key. The message in a crash file can quote text that the app was handling, so read the file before you share it.
- **Idle cost:** while Settings → Event bus is open, the page reads the event log again every 30 seconds, because each read covers the whole log.

## Traps

- `attn bus` and `attn db` open the database file directly, and `attn debug` reads files on disk. All three commands act on the instance that the shell selects, whether or not its daemon is running, and act on production when the shell selects no instance.
- **Known fault:** `garden-seed-bells` stalls permanently if you enable it after a trim removed facts that it had not read. Although `attn bus status` promises that a consumer in that state resumes at the head of the log, `garden-seed-bells` does not, and seeds stop notifying agents. Only restoring the database fixes the consumer, so on an instance never run a trim with a short `ATTN_BUS_RETENTION` while `garden-seed-bells` is disabled and behind.
- If the app stays open, it starts its daemon again within seconds. Quit the app before you stop the daemon for a restore.
- `attn debug incidents`, `diagnostics`, and `input` exit with `no such file` until the app has written its first record. An instance that nobody has typed in has no records.
- `attn bus status` reads the database and not the daemon, so it cannot show whether a consumer is stalled. Settings → Event bus shows whether a consumer is stalled.
- `ATTN_BUS_PIN_ALARM_AGE` and `ATTN_BUS_RETENTION` affect only the process that has them in its environment. Set them for both the daemon and your shell, or the two disagree.
- Settings → Task runner does not list tasks that run on a timer, so a fresh instance can show no tasks.
- Retry gives a task all of its attempts again, so the attempt count starts over.
- By default, a diagnostic report goes to the real Downloads folder. To send the report elsewhere, start the app with `RUNE_DIRS_ROOT=<folder>`, as the check does. Setting `RUNE_DIRS_ROOT` also gives the app fresh preferences, so What's new opens.
- `ATTN_PPROF` opens an endpoint that serves `/debug/vars` only. Despite the variable's name, the daemon has no CPU or memory profiles to serve.
- Without an app installed, the two preflight checks whose names begin with `protocol.` fail. Those are the only failures to expect on an instance that runs a daemon alone.
- The failed-upgrade check reads the clipboard and needs `xclip` on Linux.

## By hand

- **A crash file:** nothing in attn panics on purpose, so test crash files in a throwaway build by making the app panic on its main thread, on another thread, and inside `catch_unwind`. After the main-thread panic, the app exits, `attn debug ls` lists a `crash-` file, and the app opens again. The crash files from the other two panics are renamed to begin with `survived-` within 20 seconds.
- **A consumer that holds the log open for too long:** start the daemon with `ATTN_BUS_PIN_ALARM_AGE=1s` and leave an enabled consumer unable to read, such as the stalled `garden-seed-bells` consumer described under Traps. The daemon checks once a minute and warns when two checks in a row find the consumer in the same place. The notification reads "Event log held open by garden-seed-bells". Restore the database afterward.
- **A task that used up its attempts:** leave the background-task check's stand-in broken and wait. Naming a session gets three attempts, one minute apart and then two minutes apart. After the last attempt, the task becomes `dead` and a notification reads "Couldn’t name …".
- **A tile in a window of its own:** because the bridge types only into the main window, pop out a terminal tile, type into its window with `xdotool` on Linux, and save a diagnostic report from the main window. The report's `diagnostics.input.journeys` holds an entry with `sent` for each key.
