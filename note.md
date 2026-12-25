The shared Codex scenario test no longer fails at random on CI.

The test installs a Codex that refuses to start, then asks for `codex_status`. attn tries the new Codex in the background, so its refusal could arrive before the status answer and turn the expected `restarting` into `failed`. The fake terminal host now holds that attempt until the question has its answer. The Rust replay of the same scenarios had the same race and the same fix.

Only test code changes. The recorded answers are unchanged.
