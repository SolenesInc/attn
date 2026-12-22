Repairs two tests that went red on main after attn began reading the user's Codex `developer_instructions` before each conversation. Nothing changes for users: both failures were in the Codex stand-ins.

- The Go fake made every request on a connection wait for the one before it. It now waits only for earlier requests about the same conversation or the config, as Codex does (codex 0.179.0 answered `config/read` in 7 ms beside a hung `thread/inject_items`).
- The app harness's mock now serves `config/read`, and no longer paints developer messages as the user's words.
