Open in terminal on an ask no longer types bracketed-paste markers into a shell that ignores them.

macOS's `/bin/bash` 3.2 never turns on mode 2004, but after the 2 s grace the daemon still wrapped the typed command in `ESC[200~ … ESC[201~`, so readline showed `00~gh workflow run … pr=1763901~`. Such a shell now gets the text plain, control characters removed as before, so it stays on one line and never runs. Shells that read pastes are unchanged.

Live, isolated instance, user's real bash 3.2 and prompt:

| Build | Screen line |
|---|---|
| main | `[10:39:50] shop: 00~gh workflow run ducky-shots.yml --ref main -f pr=1763901~` |
| this | `[10:40:37] shop: gh workflow run ducky-shots.yml --ref main -f pr=17639` |
