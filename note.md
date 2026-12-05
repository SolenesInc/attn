On Linux compositors that draw no window frame (WSLg, GNOME), Rune draws its minimize, maximize and close buttons over the right end of the title bar, and they covered the profile picker. The title bar now ends one gap short of them, the same 12 points it leaves past macOS's traffic lights, so the middle gives up the room. Rune already reported the buttons' width (`chrome_insets().trailing`); attn read only the leading side.

On the WSLg compositor rig (weston-mirror with FreeRDP's RemoteApp client), before above after:

![Top right, floating](https://land-feed.caketroll.cloud/m/SolenesInc/attn/896db3cd03f106457fb6bae342713df214b059192e21c41b94e4dfc98a722e70.png)

![Top right, maximized](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6e1af84d4e2241d877a2182e107a975091af3fc121d56488ce2106d21751f31f.png)
