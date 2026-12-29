# The browser has its own page in Settings

Settings now has a **Browser** page. It holds everything about attn's browser tiles: which engine they run on, copying logins from Chrome, extensions, which sites may use the camera or microphone, and history. Before, all of this hung below one switch on the Experimental page.

Before: the browser's parts below the last switch in Experimental.

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d28082f612906e3aa0747f5547aec72a4a9a212605b1d629d030cc9f409403bf.png)

After: one page, in groups. Long lists show their first five rows until you ask for all.

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/111ddf1eaf36ac25c49998a83f316b45b93a204d63e64a16084fa98959d39d90.png)

Running browser tiles on Chromium is no longer experimental. It is still **off by default**: a new home starts on WebKit, and you turn Chromium on here. A home that had already turned it on keeps it on.

Look at what the page says while the switch is off. It names what Chromium adds, so you can decide before you restart attn.

![off](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5ae2ab27ef087d7a7e802349063a1aaacffdf2020c70d62422c067ca6b5537a5.png)

The page follows the engine. The groups that need Chromium appear only once it runs. History is the exception: if Chromium left some and you turned it off, you can still clear it.

```mermaid
stateDiagram-v2
    Off: Off, on WebKit
    Waiting: On, waits for a restart
    Running: Running, all groups show
    Failed: Did not start, on WebKit with the reason
    [*] --> Off
    Off --> Waiting: turn on
    Waiting --> Running: restart attn
    Waiting --> Failed: restart attn
    Failed --> Off: turn off
    Running --> Off: turn off, then restart
```

Settings search finds the page by words such as chromium, import, extensions, permissions and history.
