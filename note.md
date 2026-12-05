# Routed starts: two P1 fixes from review of d2c1a5417

- **A stalled outpost could win the pick.** A machine whose vitals answered within the 1 s deadline but whose clone scan did not was still ranked, with its clones read as none. It now has to answer both. Collecting scans after the deadline also dropped answers that had already arrived, at random. It now keeps them, as the vitals collection does.
- **A pin of another forge's repository could choose the machine.** `attn delegate --repo owner/name` with no `--host` matched pins by owner and name before resolving the repository. It now resolves the identity first, over the caller's machine and the machines pinned for identities the name can mean, and follows only that identity's pin.

Both are behind `repository_resolver_enabled`.
