Repairs main's red CI. Three test-only fixes:

- The timeline test for a subagent's waiting call now expects the approval's `command`, which 904fcfddf added on purpose so the phone push shows the whole command (run 50684921792).
- TestAttnDelegateWithChatStartsTheNamedHarnessInAChat now answers the delegated chat's first turn. Since 3c5d90025f that turn goes to the test as a headless task, and leaving it unanswered failed teardown about half the time (run 50686093583; diagnosis on s-3xzvzn).
- TestAnOutpostFollowsTheAttnStackSettingOfItsHome cuts the outpost's bridge before stopping it, so the home's redial cannot restart the outpost daemon ahead of the test (diagnosis on s-945cff; `-race` hid it).
