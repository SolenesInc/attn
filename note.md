Resuming a closed Codex conversation with `/resume` from a fresh terminal delivers follow-up prompts to Codex reliably again.

A recent change to how the session monitor saves runtime updates (`cd52501185`) caused `/resume` of a closed Codex session to hang on the next prompt after the terminal switched to the reopened session. This revert restores the previous monitor commit path to get `main` green while the regression is fixed separately.
