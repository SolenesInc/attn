A hidden attn stays hidden again when you open Quick Capture.

If you hid attn with ⌘H and pressed Quick Capture's shortcut, the main window came back along with the panel. This began with the switch to the small Rune fork, [febf690c5](https://land-feed.caketroll.cloud/solenesinc/attn/febf690).

macOS shows a hidden app again as soon as one of its windows opens, unless that window is marked as one that does not hide with the app. The old fork marked every panel that way. The small fork does not, so attn now marks Quick Capture's panel itself.

CI's Mac found it with Quick Capture's own scenario. On a developer's Mac the scenario could not get that far while the installed attn held the default shortcut, so it now tries the default shortcut last.

Checked in the macOS VM: the scenario fails on main with "Opening capture surfaces the hidden main window", and passes with this change.
