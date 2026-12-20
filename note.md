Landing 3a of s-ps8xkx (sessions-module-draws-attn-s-whole), behind modules_enabled.

What a module screen gains: ui.menu (attn's row menu at a part, keyboard on its first item with its ring), attn.setText (fill a ui.field, all selected), ui.popover w (a popover holding a field needs a width), attn.run session.wait / session.phoneNotifications / desktop.moveTo / crew.start|close|details and crew.manage, chief.setup, notifications.toggle, automations.toggle as keys, attn.phones data. wait_session gains optional request_id answered by command_outcome (no bus fact).

Checks: cargo test -p attn-app --test wire 1716/1716; module_menus, module_commands, modules::the_module_guide pass after the review fixes; cargo test -p attn-tile; clippy 0 warnings; make check-types, lint-go, check-native; ./internal/modules; TestACommandCarryingARequestID -race x3.
Reviews: verify-docs, verify-tests and an adversarial Sonnet reader: no P0/P1; doc fixes, a refused wait, attn.phones types, press-outside dismissal and the empty-menu focus taken in.
Nothing under mobile/**; the phone's Queue page is unaffected.
