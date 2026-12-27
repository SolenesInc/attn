# The upgrade test downloads the released attn with a login

The PTY upgrade job starts by downloading three released versions of attn. It asked GitHub without a login, and on 27 December GitHub answered the first request with 403, so `main` was red before any test ran (run 52045293218). It now downloads them with `gh`, which uses the token that the job already has.

By hand the script needs `gh` with a login. A release without `attnd` is still accepted; a download that fails is not taken for one any more.

Checked: the three downloads on Linux and the Mac archive, and that a missing release stops the script. The upgrade tests themselves run in CI.
