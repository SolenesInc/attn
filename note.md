Renames the Wire test helpers that were named after the synctest bubble, such as inBubble to inWorld. A script made every change, and only names differ. All ten shards of internal/daemon and cmd/attnd passed on 10e677ba2c, before the last rebase. An independent read found no P0 or P1.

A branch cut before this commit: run rename-bubble-helpers.py (attached to seed s-brre0b) from the repository root, commit, then rebase.
