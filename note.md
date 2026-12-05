**projects_directory is now a machine setting.** Each machine keeps its own projects folder (unset means `~/projects`), so an outpost no longer reads the home's folder. The home learns each outpost's folder from the bridge hello at every connect, and `set_setting` takes an optional `machine` to set it there. A home setting sent with a machine is refused.

Behind the new experimental **Repositories on every machine** (`repository_resolver_enabled`, off by default), **Settings → Machines** shows each machine's projects folder in its Details. **P** or **Change** edits it on that machine. A machine that isn't connected shows its last folder and offers no edit.

A migration drops each outpost's mirrored copy of the home's value. The home move's fix list no longer carries a projects_directory row, because a machine setting stays with its machine.

Trade-off: a change made with the outpost's own CLI reaches the home's record at that outpost's next connect.

![sandbox outpost's projects folder after an edit with P](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8589ef0f4e347607855fed67bb743dc5e0afd6ac3c2d4d8dfe7071c905357bb3.png)
![the home's own folder](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f2f20a40dd3936e6e3e83b50e73af4cbb9f4009da9658a97d2e3be2868af3a73.png)
