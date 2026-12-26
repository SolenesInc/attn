# A migration cannot land while the Go daemon can still come back

attn now runs its Rust daemon. For a few days it must stay possible to go back to the older Go daemon, and both read the same databases. The Go daemon refuses to open a database that carries a migration (a stored change of the database's layout) it does not know. So one new migration on `main` would close the way back.

The landing check already refused a change to the Go daemon that left the Rust one alone. A migration that arrived together with its Rust code went through. Now the check refuses every new migration, and says which one:

```
No migration lands until the Go daemon is deleted, because the way back to it reads the same databases:
  internal/store/migrations/1798232284856140_clients.sql
Keep it on its branch until then. This check goes away with the Go daemon.
```

It covers attn's four databases, and migrations written in SQL, in Go or only in Rust. The landing gate and CI both run it.

It cannot see a new field inside a stored document, because that changes no layout. The rule in `AGENTS.md` against changing any stored form still has to be kept by hand.
