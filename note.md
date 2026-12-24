The iPhone app no longer shows module screens. If your sidebar used a module's screen, the phone's Queue had a "Module screens" section at the top with a page behind it. Both are gone. The Queue now lists only crew, asks, agents and waits. Android never showed the section.

You asked for this so the phone can wait while modules settle on the desktop. A module's screens keep working in the desktop app as before, and the module guide now says they show only there, for now.

The home also stops doing the work behind it. With modules on, it sent each paired phone the source of every module, plus a running copy of attn's own data: agents, desktops, settings, machines and asks. It sends none of that now.

```mermaid
flowchart LR
  home[Home] -->|agents, asks, Garden, chats| phone[Phone]
  home -. "module sources and attn's data: removed" .-> phone
  home -->|modules and their data| desktop[Desktop app]
```

Phones that have not updated keep working: they show no module section, because the home sends them nothing to list. The two message types stay in the contract between home and phone, marked as no longer sent. Taking them out would mean refusing phones already installed, so they go the next time the oldest supported version rises.

The view that draws a module's tile inside the phone app stays, with its test screens, because the plan that brings modules back to the phone builds on it.

The iPhone, then Android, each paired with a test home that has modules on and its sidebar set to a module's screen. No "Module screens" section shows:

![iPhone Queue](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e7970a82e967eb143584baaca689c910a8c9f3d5cd2bf7a04b75946335b8b3ba.png)

![Android Queue](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cef14fed7af1ec432e9930cf2bbe2c14e6a40e144adde9fc127c579e30895ce7.png)

The red line on Android is about push notifications. The test build has no Firebase account, so it is not part of this change.
