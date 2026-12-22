Showing a leaf that is already placed and selected now tells only the app that asked.

The daemon sends the other windows of a profile the desktop arrangement when it changes. It compared the whole message, which includes the profile's last use, and a show moves that time. So a repeated show sent every window an arrangement in which nothing else had changed. The comparison now leaves the last use out, and the other windows still get it through `profiles_changed`.

`TestShowingAPlacedLeafSelectsItForEveryClientOfItsProfileAndSurvivesARestart` now runs the daemon as a program, and fails when the last use is compared again. An independent reader looked for state that a window could miss, in the native app and the phone app, and found none.
