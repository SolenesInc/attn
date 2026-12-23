A module screen can now draw attn's sidebar the way attn does. Crew pills, the pill strip, desktop chips, the desktop strip, the snooze menu and the small rename form are parts that a screen asks for by name (`ui.crewPill`, `ui.pillStrip`, `ui.desktopChip`, `ui.chipStrip`, `ui.snoozeMenu`, a `ui.popover` with a `title`), drawn by the same code as attn's own sidebar.

attn, not the script, owns the second press that starts a resting crew member. Escape, a press elsewhere, the keyboard leaving or 4 seconds let the pill go.

The Sessions module draws its sidebar with these parts and drops its own copies, so the two sidebars look the same. This reaches only people with `modules_enabled` on. The Sessions module gains no feature, and attn's own sidebar does not change.
