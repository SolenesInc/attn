# Nine more of attnd's unit tests live in attn-git

The second of the landings that take the unit tests out of the daemon's crate, so that a landing compiles the daemon once instead of twice.

Moved to `attn-git`, with the code they test: who may use, make or remove a checkout; where a repository is on the machines; and which machine a start by repository goes to. The daemon keeps the parts that read its store or ask other machines.

Two small changes in shape, none in behavior: the table of checkouts keeps only the names of what the last daemon left halfway instead of whole records, and "unreachable" is now a health next to ok, busy and strained.

Every moved test has the same name and body as before.
