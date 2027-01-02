# Turn one choice of a delegation role off, and keep it

You can now switch off one alternative of a delegation role, for example while its provider is out of quota, and switch it back on later. It keeps its name, model and condition. Before, you could turn off a whole role or the whole table, but a single alternative could only be edited or removed.

Open the alternative in **Settings → Delegation** and choose **Turn off**. The row fades and shows **Off**, and the button becomes **Turn on**:

![An alternative that is off](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6c40c2c10704f91950dcda4e6a6a5b0ebdd3c4f83e6128215fd75a7f38bc1d04.png)

The role's row counts what is off, and so does the line under the table:

![The table with one alternative off](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d90179274f5b067d2fd7fabc4c6d339058407765d0a66f97f76b249993b2db92.png)

The command line does the same with the role and the alternative:

```
$ attn delegate roles disable builder/copywriter -m "Out of quota"
revision 4
  builder/copywriter: turned off
undo: attn delegate roles rollback

$ attn delegate roles enable builder/copywriter
revision 5
  builder/copywriter: turned on
```

While an alternative is off, agents do not see it in the list they choose from. An agent that names it anyway, perhaps from an older list, is refused and told what to do. attn does not quietly start the role's default, because that is a different model from the one the agent asked for:

```
$ attn delegate --role builder --choice copywriter …
choice "copywriter" of role "builder" is turned off. Leave out the choice to use the role's default, or pick another one from attn delegate roles
```

A role's default cannot be off, because the role would have nothing to fall back on. Turn the role off, or make another alternative the default first.

Nothing turns on or off by itself: the switch is set by hand. Tables saved before this change read as on, and undo and rollback cover the switch like any other edit.
