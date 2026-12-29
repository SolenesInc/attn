The full macOS run failed on five tests, which held back v0.19.0. Four of them were wrong about macOS, and one found a small bug.

- **Fixed for users:** Retry on a chat that attn could not save is no longer refused with "the chat is working" when it is pressed right after a restart.
- **Test worlds in Rust** now live under the real path of `/tmp`, which is a link on macOS.
- **Two terminal tests** ran the bash 3.2 of macOS since each test world got a home of its own (9b9f327156). They now run the newer bash that CI installs. On a Mac without one on the PATH they fail, as they did before.
