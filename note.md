Two test suites outside the landing gate still sent the old untagged `{path, machine}` subject shape after `437f050a2e` switched attn to tagged `{"attn": "file"|"folder", "path": ..., "machine": ...}` values.

- Updated the outpost-rekey store test (`a_modules_tile_keeps_its_file_when_its_outpost_is_pinned_under_a_new_id`) to pass tagged file and folder subjects for rekeying while keeping an untagged `{machine, path}` subject to prove it stays untouched.
- Updated `outpostDesk.run` in the outpost module-program stack tests to pass `"attn": "file"` on the tile subject so commands route to the outpost again.
