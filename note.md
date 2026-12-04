Clicking a run in the automations drawer's run history now reopens its agent when that agent has closed, as a run in the automations queue does when it has nothing for you. The click goes through the ledger's Reopen (`session_reopen`), then opens the agent on its conversation; a live run opens as before. Before this change the click was refused with `session_closed`.

![The self-closed run reopened from run history](https://land-feed.caketroll.cloud/m/SolenesInc/attn/afde21dacbd1c5c3441aa9b99ea6f725ce9b112fbd16bbccbcd9dc831f4db87f.png)
