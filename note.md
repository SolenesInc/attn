Plugins and upcoming module Git installs now share one shallow-clone fetcher across the Git client, module library, and daemon. Nothing changes in CLI syntax, user-facing wording, or the wire protocol.

Previously, plugin Git installs lived privately inside the plugin loader, lacked branch or tag selection, left `GIT_TERMINAL_PROMPT` unset on shallow clones, and kept a second direct-clone fallback that only tests ran. Moving the helpers to `attn_modules::git_source`, extending the Git client's shallow clone to accept an optional branch or tag while defaulting `GIT_TERMINAL_PROMPT=0` when absent, and exposing one shared cloner from `attnd-api` gives both plugins and modules a single path through the daemon's Git executor and login environment.

How plugin installs and the upcoming module Git install/update slice (`s-wndsg3`) share the fetcher:

```mermaid
flowchart LR
    Plugins["attnd-plugins<br/>(plugin install / update)"]
    Modules["attnd-modules (s-wndsg3)<br/>(module install / update)"]
    Helper["attn_modules::git_source<br/>(URL check, redaction, git_head)"]
    Daemon["attnd-api<br/>Daemon::git_source_cloner"]
    Git["attn_git::git::Client::clone_depth_one<br/>(--depth 1, optional --branch, GIT_TERMINAL_PROMPT=0)"]

    Plugins --> Helper
    Modules --> Helper
    Helper --> Daemon
    Daemon --> Git
```

Callers pass a required cloner into `clone_git_source` and `InstallOptions` instead of falling back to a separate subprocess helper, so every product path and test exercises the same `Client::clone_depth_one` implementation.
