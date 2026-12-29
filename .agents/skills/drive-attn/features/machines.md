# Machine health

attn shows how busy each of your machines is, which agent the work belongs to, and which processes run on each machine, so you can find what slows a machine down and stop it. The machines are the home's own computer and each outpost. attn gives each machine one health word: `ok`, `busy`, `strained`, or `unreachable`.

- **People:**
  - `machines.open`, the palette command "Open Machines", and the Machines button in the title bar open the Machines tile, or jump to that tile when the desktop already has one. The tile draws each machine's load over time as a river and lists the processes under the river. The tile is also the only place where attn stops a process.
  - The Machines button in the title bar draws one bar for each machine, at most five, and keeps the machines in the worst health. When you hover over the button or focus it with the keyboard, a card opens and names the machines whose health is not `ok`.
  - **Settings → Machines** shows each machine's health and the groups that attn can route a delegation to ([outposts.md](outposts.md)).
  - While delegation routing is on, you can choose where new delegations run from the menu at the foot of the Machines tile, from a machine's own card in the tile, or with the palette command "Route <name>'s delegations…" ([delegation.md](delegation.md)).
  - In their own shell, people run the same commands as agents.
- **Agents:** agents run `attn machine ls` to choose a machine for work, `attn machine ps` to see what runs on a machine, and `attn session routing` to set where a session's delegations go. No command stops a process.
- **Triggers:** each machine records its own load every 10 seconds, even when nobody is watching. attn takes all other readings only when the app or a command asks for them.

## Differs

- **Health word:** attn assigns a machine the first health word that applies, in this order: `unreachable`, `strained`, `busy`, and `ok`. A machine is `strained` when work waits for memory or disk, when memory is nearly gone, or when a volume has less than 10 GB free. Because of that disk threshold, a volume that is nearly full keeps even an idle machine `strained`. The [guide](../../../../docs/guide/reference/machines.md#health) lists every threshold.
- **CPU figures:** each CPU figure is the average since that machine was last asked, or over a fresh quarter of a second when nobody asked for 20 seconds. Because the app and the commands share that last-asked moment, the two rarely show the same number.
- **How often the app asks:** the app asks for fresh readings every 2 seconds while a Machines tile is visible, and every 10 seconds for the Machines button alone. The app does not ask while the window is hidden. The button and **Settings → Machines** can therefore be 10 seconds behind.
- **History and restarts:** the river goes back up to an hour, but only as far as the daemon has recorded, and reads "not recorded" before that point. Because each machine's daemon keeps its own history in memory, restarting that daemon loses the history. An app that keeps running through the restart keeps what it had already read.
- **Colors:** only agents that work together in a delegation chain get a color, and only five delegation chains at a time, first those that used the most. A chain keeps its color while it stays busy. Every other agent is gray.
- **Order of the list:** in the process list, owner groups change places at most every 10 seconds, and stay fixed while the pointer is over the list or a row is chosen. Changing the filter or sort reorders the groups at once.
- **Profiles:** in the Machines tile, and when an agent runs `attn machine ps`, processes from another profile's sessions count as attn's own. When you run `attn machine ps` in your own shell, attn shows which session those processes belong to. When an agent runs `attn machine ls`, attn counts only the sessions in that agent's profile.
- **Delegation routing:** the routing controls appear only while `delegation_routing_enabled` is on and the home has an outpost. A delegation that names a folder instead of a repository stays on the caller's machine regardless of the routing setting, and its result gives the reason. `attn session routing` is refused while the setting is off.
- **Stopping a process:** attn identifies each process by both its process ID and its start time, so attn never signals another process that later reuses the same ID. attn can signal only processes that the daemon's user can signal, and the row shows the refusal otherwise.
- **macOS:** the macOS kernel reports memory pressure as a level. macOS does not give attn the CPU and memory figures of another user's process, so those fields read `—`.

## Traps

- The process list includes every process of the user, including attn's own daemon, the user's production attn, and other agents' work. Stopping a process does not ask for confirmation. Start a process of your own with a unique name, filter by that name, and compare its process ID before you press a stop button.
- The filter also matches the command line of whatever process typed it. Any shell command or script that contains the filter text therefore appears in the list too.
- Known fault: the filter falls behind on a loaded machine. Each typed letter asks every machine for its whole process list again, and the daemon answers those requests one after another. With load at four times the number of cores, 24 letters took more than 10 seconds. Type a short filter, and wait until the rows match what you expect before you press anything.
- Known fault: pressing Escape while the filter holds text clears the filter and moves keyboard focus out of the filter. Dragging a river moves keyboard focus out of the filter too. Typing, arrow keys, and the tile's shortcuts then do nothing until `machines.open` returns keyboard focus to the filter.
- `machines.kill`, `machines.sort`, and `machines.route` work only while the filter has keyboard focus.
- The filter text, the sort order, and the chosen row survive closing the tile, so a Machines tile you just opened can already show a filtered list. Narrowing the tile to one machine or one delegation chain resets only when a new tile opens.
- Going back in time needs a daemon that has recorded for longer than the river spans, which the left end of the time axis shows. In a wide tile, that takes several minutes after the daemon starts, and the check waits for it.
- The daemon writes a log line for each signal that attn sends, such as `machine_signal: term to pid 4711`, and writes no line when reading processes.

## By hand

- **An outpost that answers:** this check needs a second machine enrolled as an outpost ([outposts.md](outposts.md)). Run a build in a shell on the outpost. The Machines tile then shows a river for the outpost and lists the build under that shell on the outpost, and `attn machine ps` with the outpost's name lists the same group. The checks use only an outpost that never answers.
- **Delegating to an outpost:** this check needs the same outpost, with delegation routing on. Press "Send new agents here" on the outpost's card, and delegate from an agent that works in a repository. The new agent runs on the outpost, and the header of the first agent's tile names the outpost. The checks prove only that the routing choice is saved and shown.
- **A machine under real load:** start a build that keeps at least 80% of the cores busy, and keep its process ID so you can stop the build. The river grows, and the machine's health changes to `busy`, or to `strained` if the build also fills memory. After the build ends, the machine's health returns to what it was.
- **macOS:** this check needs the macOS VM ([macos-vm.md](../../../../docs/internal/macos-vm.md)). A process of another user, such as root, shows its short name with `—` for CPU and memory.
- **A refused stop:** this check needs a machine of your own, such as the VM, because it signals a process that you did not start. Try to stop a process of another user. The process keeps running, and its row says why.
