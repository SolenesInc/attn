Quick Capture now records how it handed the keyboard back on each hide. Its automation `state` shows this as `handBack`, and the macOS input driver's `wait_frontmost` stops after 10 s and names the app in front.

native-quick-capture failed on main (ci-macos run 49222724079). After a send, attn stayed the active app instead of giving the keyboard back to the app the panel was opened over. This is the third such failure, and nothing recorded which of the panel's four hand-back paths ran. The next failure's `failure-state.json` and error text will name it. Behaviour is unchanged.
