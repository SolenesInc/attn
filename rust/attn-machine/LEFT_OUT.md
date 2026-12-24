# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. `machinehealth` leaves nothing out.

## All packages

- Go's tests that show wiring. The tests here compare values that Go prints (`internal/rustvalues`), move the step clock, and start processes of their own.
- Options that only Go's tests set. They are constants here.
- The time zone of a time. Times are written in UTC.
- The words of Go's JSON reader and number parser. The words are serde's and Rust's.
- A field whose name differs only in case, and `null` in place of a whole record. They are refused or read as missing. attn writes neither.
- A folder given as a program. The refusal says `permission denied`, where Go says `is a directory`.
- The `_other.go` files for systems that attn does not run on.

## analytics

- `HTTPClient` and what calls it. Nothing sends. The refusals that a server answers are read here, with Go's texts.
- The panic for a payload of `null` with derived traits. The traits are sent alone.
- The same gzip bytes. The unpacked content is the same.

## courier

- The same deflated bytes. Go's compressor and zlib-rs choose differently; a screen reads back the same content.
- One lock for all couriers while a source opens. Only a carry of the same id waits.

## daemonctl

- `HTTP_PROXY` and the like for the health request, which goes to this machine.
- Entries of the environment that are not UTF-8. The daemon starts without them.
- `lsof` from `PATH`. It is `/usr/sbin/lsof`, where macOS has it.
- A wait without end for `systemctl` or `lsof` to start. It ends after a minute.

## diag

- Go's profiles. `/debug/pprof/` answers 501 and names what to use in its place.
- `go_version`, and the numbers of Go's heap and collector, in `/debug/vars`. `tasks` takes the place of `goroutines` and `workers` that of `gomaxprocs`. Their readers have to change before a release ships the Rust daemon: `scripts/measure-syncthing-idle.py`, `app/scripts/real-app-harness/scenario-perf-baseline.mjs` and `docs/guide/reference/telemetry.md`.
- `Start`, `Close` and `Addr`. `serve` takes a listener and ends with its lifetime, which cuts a request that is being answered. Go gives it 2 s.
- The removal of `footprint`'s folder when the caller drops the future halfway. It is then removed on the thread that drops it.

## jobs

- The recovery of a panic in a handler. The panic stops the daemon, and the next start counts it as that job's failure (`attn_rt::panics`). A cron kind that does so 5 times without a good run between is left off, and `cron_entry` says why. A start by another build begins the count again. Go fails each run and goes on.
- A job's name in the record of a panic on a task that its handler started. The record then names no job.
- A start after a stop. A runner starts once.
- `errors.Is` on why a handler's context ended. `CtxError::Cause` holds the text, also for a timeout.
- The JSON form of a `Job`. Nothing writes one; the store keeps columns.
- A payload nested past 128 levels. `Job::decode_payload` refuses it, where Go reads 10,000. attn's payloads are flat.
- Encoding of a handler's result. A handler returns JSON; `encode` makes it.

## machinevitals

- A memory level that nobody knows in `ATTN_TEST_MACHINE_VITALS`. It reads as normal.

## procreap

- `null` for a command that has no words. `[]` is written, and both are read.
- Glob characters in a folder's name. The name is taken as it is.

## supervise

- A lifetime for the children. A supervisor has one of its own, which nobody waits for, so `shutdown` has to run before the daemon ends.
- The refusal of a missing start function. The type asks for one.
