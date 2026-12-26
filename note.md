# A focused picker no longer takes your shortcuts

When a picker has the keyboard, pressing 2 picks its second option. It also took Cmd+2, Ctrl+2 and Alt+2 that way. So a person who clicked a picker and then pressed Cmd+2 to go to another desktop stayed where they were, and their answer changed. A picker now takes only the bare digit. This holds in the surfaces that agents show and in modules' own screens.

| Keyboard on a picker | Before | Now |
|---|---|---|
| `2` | picks the second option | picks the second option |
| `⌘2`, `Ctrl+2`, `Alt+2` | picks the second option | left to the app, such as switching desktops |

A module can also put its own keys around a picker, with `ui.keys`. When the picker was the only thing inside, the module's keys replaced the picker's: a digit picked nothing, and Space and Escape did not reach the module. The change that brought step-by-step reviews to module screens gave the picker its own place for keys, which fixed this. This landing adds the test that keeps it so.
