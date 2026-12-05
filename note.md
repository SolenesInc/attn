Machine health now shows in the app, behind the experimental `machines_enabled` (off by default): a Machines tile (⇧⌘M, Ctrl+Alt+Shift+M on Linux, or the palette's Open Machines) with a card per machine and the chosen machine's vitals, a title-bar chip naming the worst non-ok machine, and health on Settings → Machines rows. The app asks `machines_read` every 2 s while a tile shows and every 10 s for the chip alone, and an answer that changes nothing on screen draws nothing (measured: 0 frames per chip answer, 1 per tile answer).

![Machines tile on macOS, a guest load turning the card busy](https://raw.githubusercontent.com/victorarias/attn-pr-evidence/6706c626dc6f123348741fef83e9e2e274fb2806/machines-tile/mt-machines.gif)

![tile-build](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cf9b4b3f024679230203dfd771593cf2732a922c5aaf5658b280ba57c6780875.png)

![tile-idle](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c0bae455383bafefa285ec409b1e1ad57c41b99a5f2e095ec402f5962c88a457.png)
