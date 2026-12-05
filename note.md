The user, during C48 on ai-sandbox: 'what is the uuid in "sign in to agy in $uuid"? the subtext on that message can be removed.'

- The sign-in card titled an outpost by its id (provider.host). It now names it the way the chat's state line does (desktop::host::outpost_name), and falls back to the id only when no outpost row has it. Download and install wording use the same name.
- The signed-out card drops its subtext ("X has no account on Y yet. Send waits until it has one."), which repeated the title.
- Tests: the outpost sign-in test asserts the title "Sign in to Script on studio"; the Settings download test now expects the outpost's name where it had pinned the id.
