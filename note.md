Rebuild the remaining 13 Settings pages (**Delegation**, **Skills**, **Costs**, **GitHub hosts**, **Phones**, **Clients**, **Plugins**, **Updates**, **Experimental**, **Task runner**, **Event bus**, **Analytics**, and **Machines**) with `SettingGroup` cards and concise copy, completing the Settings rebuild (`s-r9r70r`).

- Preserves `Settings → Browser` (`835ea37706`) untouched; shared `SettingItem` `.wrap_anywhere()` keeps long identifiers and hostnames inside cards at narrow widths (`800×600`, `1.5×` text) with zero clips or overlaps.
- Adds guide reference passages for Skills/Attn Stack (`delegation.md`), Task runner (`sessions.md`), and Event bus (`telemetry.md`), plus two guide route fixes (`desktops.md:61` `**Settings → Appearance**`, `phone-app.md:262-264` `**Notifications**`), and restores contiguous search phrases across all Settings pages in `sections.rs`.
- Approved by Victor in `a-wep93a`; pre-landing adversarial (`407a66f8`) and docs/tests (`5139107e`) reviews found 0 P0 / 0 P1.

### Before and after

![Experimental before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/104c89a065433ef431b6b4030475ed048231ccda05f310c0d1ddbb71cb4f055c.png)
![Experimental after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/38705e65d6ddf4bb3ff06c01ff8e0034d4ea76530930186d8ac1b1bb771c3eaa.png)
![Plugins before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9d4c3a9579b9ff28e8cd1e7e3d3fea9c9b17712bf44e2a1a50ba5ec4dfe80e45.png)
![Plugins after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4d8635586482df8005a4ddaa2d57faf060b6cae8141883583c0854582806a941.png)
![Task runner before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b660e132285c3df44b0fbd1708e1f22dc1652f609607aa6da98201f0ace3bfa5.png)
![Task runner after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a805333a8c6202187f7c5b6b9c72fdf3c19ed119ff57c63a671f88b6664a51cb.png)
![Event bus before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f73e0372b1eca804955745707d0bb5b3edf2792613b7f45603f3e9c0c06b9ead.png)
![Event bus after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/82d81bcd6f94c8fdc99715a611b2538193bbf59c666c84a951216165f0cc4119.png)
