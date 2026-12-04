# A view command that stays keeps its own last values

A view with two commands could show a removed command's values under the one that stayed, after the other's script changed and you came back to its desktop. A command now reads another line's last values only when it really took that line's place. Fixes the bug review of main found in 6d33c5d49.
