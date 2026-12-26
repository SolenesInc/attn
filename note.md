# No full macOS run before a change to rust/ lands

The testing guide asked for one before each landing. Now it asks for the Mac tests of the changed part only, by name, and only when the change touches code that a Mac alone runs. Decided by the user on 26 December.

CI on main still runs the full macOS list after a change to rust/. That changes separately.
