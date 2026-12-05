**`view shot` works on views without a script.** A scriptless view tile built its body inside a `memo` keyed `tile.<tile>.document.view`, and Rune gives a memo's root the memo's id as its key, so the `tile.<tile>.view` key that `view shot` captures never existed and every shot was refused with `no mounted element`. The memo is now keyed by that root key. A shot of a scriptless view is the whole view from its top, even past what the tile shows or where it is scrolled; `view shot`'s help now says so. Scripted tiles are unchanged (pictured at the tile's size).

Live on a non-production instance: scripted and scriptless view files, a kept and a built-in view on Home, a popped-out tile, and a long view scrolled to its bottom, through the CLI and the tools.

![A scriptless view's shot](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6fb0861922d164793da20e71ea715a2a8450d90b039d37a259dacadbbf8817de.png)
![The long view scrolled to its bottom in the window](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0b119d480a92f85fe29a0059c8948d48c0c01b7c49abbcd11f4981170bab32d2.png)
![Its shot: the whole view from the top](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9cfbc04284941cd4e0759de2261e60267bfca0af81bf2a8fb1a0543c5d1ba076.png)
