Save a file in a module's folder and it runs. No command is needed, with `modules_enabled` on.

The home watches each module's folder. A save is checked and runs as the next version. When a save has a problem, the version before keeps running, and `attn module show` lists the problem with its file and line. Every profile now has a folder for each built-in module, which follows attn's updates until you change it.

One edit of the Sessions sidebar, before the save, after it, and after a broken save:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a574d37565835a17534f2ee3950f04f7f2661a751106dcec0c1bbcfcdfd843e9.png)
![After the save](https://land-feed.caketroll.cloud/m/SolenesInc/attn/476d534c46b3270bcfe9a4db321ca7641d1b7b3f12ef392274415d00e1af3ebd.png)
![After a broken save](https://land-feed.caketroll.cloud/m/SolenesInc/attn/28951d7152c8dd72de67d06195f038e1e5df0a4a8d79b7d6c01304a667e724d0.png)

Ten idle minutes on a copy of a real profile cost the home 388 ms of CPU, against 374 ms before this change.

Until step 2 of the plan lands, the folder keeps your edits after an undo, so the next save there or the next start of the home runs them again.
