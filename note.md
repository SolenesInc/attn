Orchestrator follow-ups to b663370f7 and bfedb9582.

- Doc comments: Accounts::asked and paste_changed had been added between an existing doc and its fn, so two docs stacked. Each doc is back on its own fn.
- The paste field now bumps the accounts' revision inside its on_edit accessor (paste_field). That is how every other field drawn in the tiles memo does it (browser address_mut, markdown composer_text, view answers.writes, view typed fields). paste_changed and the extra on_change are gone. The regression test a_code_pasted_after_the_keyboard_left_the_field_shows_there_and_is_sent_once still passes.
