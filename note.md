The Garden keeps the keyboard when you open it during a profile switch. Before, if the switch landed on an empty desktop after you opened the docked Garden, the desktop's launcher took the keyboard, so Escape no longer closed the Garden. That made native-garden-walk fail in its teardown on CI (s-tmf0qm). The launcher now takes the keyboard on arrival only when no open drawer has it.

CI's screenshot from the failing run: the Garden is open, but the focus ring is on the launcher's "Project or path" field.

![Launcher field focused while the Garden is open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/879a4f66823802b6ca562385ebbd331568f2db5fbdf94b349a529c8782cd1c5b.png)
