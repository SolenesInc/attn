The desktop's chat watch and page reads now live in `internal/daemon/chat_watch.go` instead of on the desktop's socket. Nothing changes for users. The Home Gateway will bind the same code to a paired phone, so a slow open, a profile switch and a dropped connection are handled once for both.

Three promises about a watch that is still opening gained tests: an early acknowledgement reaches it, a client that left can come back to it, and a switch to another profile and straight back still ends it.
