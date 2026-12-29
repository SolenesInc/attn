# Four faults that the drive-attn checks found are fixed

Turning the `drive-attn` feature pages into checks that run keeps finding small faults in attn. These four could cost a person data, a choice or a keystroke.

| What you did | Before | Now |
| --- | --- | --- |
| `attn doc delete notes tasks t1 --help` | deleted the document | prints the help and changes nothing |
| `attn doc undefine notes tasks --help` | removed the collection and its documents | prints the help and changes nothing |
| Closed What's new, then opened attn again | What's new could cover the app a second time | stays closed |
| Opened the palette while a program waited to be paired, and typed a space | the palette opened behind the dialog, and the space pressed Deny | the shortcut does nothing until you answer |
| Searched for a model in Settings before the list of models had arrived | the match showed, but Enter did nothing | the first match is marked, and Enter picks it |

**Doc commands.** `undefine`, `put` and `delete` read the arguments they needed and ignored the rest. They now refuse anything left over, and name it. `--help` or `-h` prints the help for every `attn doc` command.

**What's new.** The app opened its saved preferences at launch but handed them over only with the window, so a step that ran earlier found nothing saved. It showed only when the daemon answered before the window opened. The preferences are now there before anything runs.

**Dialogs that wait for an answer.** The confirmation before a pull request is merged had the same gap as the pairing dialog and is fixed with it. Quitting attn from the keyboard still works in both, because another program opens the pairing dialog, and you should not have to answer it to quit.

**Model picker.** A result you marked stays marked when more models arrive. If it is gone from the new list, Enter picks nothing, as before, so you never save a model you did not mark.
