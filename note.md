# OpenCode terminals list configured providers on a cold server

OpenCode 2.5.1 lists its built-in providers first and the ones its configuration names (such as a company gateway) 0.4 to 0.7 s later. attn used a new OpenCode server as soon as it listed any model, so the first model catalog after a start missed configured providers. attn now waits until the list stops growing for a second, bounded at 5 s. Still behind `opencode_terminal_enabled`.
