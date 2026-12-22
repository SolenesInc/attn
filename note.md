The Sessions module now draws its agents with the same rows and marks as attn's own sidebar, from one place in attn-ui. Before, it built them out of plain boxes with copied numbers, which drifted from the sidebar.

Any module can use the parts: `ui.agentRow`, `ui.logo`, `ui.dot`, `ui.askMark`, a settling line the host keeps moving, and menus and popovers that hang from a list row.

Two things change in attn's own sidebar, for everyone:

- The ask mark is a button that opens the agent's oldest open ask. It now sits at the row's end, after the age, so it stays put under the pointer.
- With harness logos off, the state dot is whole beside the desktop's number.

attn's own sidebar:

![attn's own sidebar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fa8af34db4ef8e38e55b9b8da9865e365952e618bc6164db7929617cdbf70632.png)

The Sessions module in the same place:

![The Sessions module's sidebar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4a4521c327157453a3596e3b1f586ee0142b6f9519f035d5d163ae7c0c7f5349.png)

A hovered row with an open ask, before and after. The controls used to cover the ask mark:

![A hovered row before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eae93cfd45b079320ccf2c5c328e183d3388ccde2ea98657f4a2b7fae73008a8.png)

![A hovered row after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c6b35e08bedbb72470106536ae2ddaa1e96ff8307cae0af056e5adb05569f6a5.png)
