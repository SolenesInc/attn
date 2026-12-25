The Rust daemon, which no app or release uses yet, now keeps conversations the way the Go daemon does.

attn copies a closed agent's conversation into one packed file, so that the agent can be opened again after its harness has deleted the original. A copy stays for as long as an open seed, a crew letter or a pin points at it, and for a grace period after that.

```mermaid
flowchart LR
  seed[open seed] --> pass
  letter[crew letter] --> pass
  pin[pin by the user] --> pass
  pass[keep pass] -->|pointed at| copy[packed copy]
  pass -->|nothing for the whole grace| gone[copy deleted, its record stays]
  copy --> resume[files put back before a resume]
```

The file format is the same in both daemons, and a test in each language reads a copy that the other packed. When anything that could point at a copy cannot be read, nothing is deleted. That is also why a pass does nothing on the Rust daemon today: its garden is not converted, so it cannot read the seeds.
