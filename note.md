# Two module tests that kept main red pass again

Only tests change. A new module's program has started by itself since `18c92c6216`, and two tests did not follow.

One test made a module, noted where the app's log stood, and then waited for the program to report its process number. The program had often reported it before the test noted the place, so the test waited a minute for a line that was already there. It now notes the place first.

The other test had gained a step that pushes a module with a script. attn checks a script with a separate program, `attn-module-check`, which CI's daemon jobs do not have. That step is now a test of its own in the group that CI runs with the checker. It still shows that a plugin's program waits for a start when a restore brings the plugin's version back.
