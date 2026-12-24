The Rust code that asks GitHub now takes the same way through a network as the Go daemon does. It is in no app or release yet.

It had an HTTP client of its own, and that client followed other rules for proxies than Go's:

| The machine has | Before | Now, as in Go |
|---|---|---|
| `HTTPS_PROXY=socks5://…` | every request failed: "unsupported scheme socks5" | the proxy is asked for GitHub by its name |
| a proxy, and a GitHub stand-in on the same machine | the request went to the proxy | the request goes straight to the stand-in |
| only `ALL_PROXY` | the request went to that proxy | `ALL_PROXY` is not read |
| `NO_PROXY=.github.com` | `github.com` itself skipped the proxy too | only names under `github.com` skip it |
| no certificates | no request could be sent | only a request that needs a certificate fails |

The Rust code for cloudlink and downloads already followed Go's rules. Those rules moved to the shared foundation crate, and both now build their clients there, each adding only what is its own:

```mermaid
flowchart LR
  git["GitHub client<br/>(attn-git)"] -->|"adds: kept connections"| shared
  net["cloudlink and downloads<br/>(attn-network)"] -->|"adds: a new connection each time"| shared
  shared["shared client<br/>(attn-foundation)<br/>proxies, certificates, ten requests at most"] --> env["the environment's proxies"]
```

One thing changes for cloudlink and downloads: an answer that a server sends gzipped is unpacked, as Go's client does.
