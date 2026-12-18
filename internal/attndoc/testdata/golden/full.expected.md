# Relay reconnect design

Tracks [Relay reconnect](attn://seed/s-7k3f9m) — **two** fixes & *日本語🚀*. See [spec](knowledge/relay.attndoc).

## Options

| Option | p95 | Notes |
| --- | :---: | ---: |
| **Keepalive** | 1.1 s | Pings every 20 s<br>`cloudlink` redials \| fast. |

> [!WARNING]
> - [x] Measure idle drain
> - [ ] Verify LTE handoff

**Rollout details**

Ship behind `relay_v2` first.

- Alpha
- Beta
  3. Third

> Keep it simple.

```go
fmt.Println("hello <world>")
```

```mermaid
graph LR
  A-->B
```

---

![Relay diagram](assets/relay.png)

<details><summary>Raw</summary>kept</details>
