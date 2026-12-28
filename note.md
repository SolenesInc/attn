The two Linux machines that test attn's landings now keep a finished build for 20 minutes instead of an hour.

mbx is the tool that shares compiled code between checkouts and deletes old build folders when space runs short. Since earlier today it leaves a folder alone for an hour after its last use, so that an install can still copy the programs out of it. An hour was too long. Folders that must stay count toward mbx's space limit, so on a busy machine it deleted more of the crates that all checkouts share, and later builds had to compile those again.

On one development machine, 17 checkouts were built within an hour. One cleanup there would delete:

| Version | Shared crates deleted |
| --- | ---: |
| before the rule | 5.1 GiB |
| one hour | 13.2 GiB |

With 20 minutes, the build folders on that machine stay within their limit, so the extra loss goes away. The longest build that an install waits for took 10 minutes and 39 seconds, so an install still has about twice the time it needs.

The setup script for these machines names the mbx version and its checksum, and this change moves both to 2.6.0-fork.9. On both machines, a test folder last used 15 minutes ago stayed and one last used 25 minutes ago was deleted.
