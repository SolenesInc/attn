# A module's screen stays where you scrolled it when a notice appears above it

When a program of a module stops or changes, attn shows a notice above the module's screen, such as "feed changed". Since the last landing about tiles of a lost machine (c7b98be), that notice also threw a scrolled list in the screen back to its top, and it stayed there after the notice went.

Now the list keeps its place:

| | Before | Now |
| --- | --- | --- |
| You scroll a table to row 60 | row 60 | row 60 |
| A notice appears above it | the top | row 60, a little lower on the screen |
| The notice goes | still the top | row 60 |

That landing put a new layer around each module's screen, to dim it while its machine is away. The app recognizes a part from one drawing to the next by its name, or by its position when it has none. The layer had no name, so when the notice took the first position, the app took the layer for a new part, and everything in it lost its scroll position. The layer now has a name.
