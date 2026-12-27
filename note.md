The Rust daemon gets back three checks that were lost with the Go code. A change that breaks one now fails `make check-rust`.

- **Messages to apps.** Code that sends to every connected app, or that broadcasts outside the code that reacts to a fact, is refused. The 46 places that stay each say why.
- **Reads in requests.** A request's handler must read the store of the caller's profile. Where it has to look past it, it calls `across_profiles("why")`. `scripts/rust-profile-store` checks this.
- **Printing.** The daemon runs with its output thrown away, so only the command line's own code can print.

Nothing a person sees changes. Two known gaps stay: a change of a phone's bell or of a session's routing still tells the apps without a fact, and what a database migration logs is lost when the daemon runs in the background.
