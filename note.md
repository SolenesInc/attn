You can edit the built-in bots module again. attn checks a module's scripts before it runs your version, and that check loads each script on its own, with no card to show. The script that draws a routine's failed run read the run's time as it loaded, found none and stopped with an error. So every edit of the bots module was refused, even one that did not touch this script.

The script now loads without a run. In a chat nothing looks different, because a card there always has one.

The same error had failed a CI step on `main` since the card for a routine's run landed. The landing gate had not run the check for that change. It now runs it whenever a file of a built-in module changes.
