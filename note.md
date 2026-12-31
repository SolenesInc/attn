# Windows on an outpost list the home's sessions again

An outpost is a machine whose daemon works for your home machine. It keeps a copy of the home's terminals, stored under the home's profile. Asking an outpost's window for that profile's sessions shows them again. Since `2b95da34bb` the list came back empty.

That earlier landing taught `attn session list --profile` to take a name or an id, and also limited every window to its own profile. Windows on a home were already limited before their request reached that code. The new limit therefore only cut off the callers that are meant to see a whole machine.

```mermaid
flowchart LR
    W["Window asks for a profile's sessions"] --> S{"Daemon serves its whole machine?"}
    S -->|"No, a home"| C{"Its own profile?"}
    C -->|No| R["Refused"]
    C -->|Yes| L["Read the sessions"]
    S -->|"Yes, an outpost"| L
```

An outpost does not know the home's profiles, so it reads an id it does not recognize as given. A mistyped id sent straight to an outpost therefore gives an empty list, not an error. The `attn session list` command is not affected: it always runs on the home, where an unknown profile is still refused.
