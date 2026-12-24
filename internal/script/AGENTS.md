# Script runner

- `rust/attn-script` is this package in Rust, and the running daemon calls none of
  it. Both engines run `testdata/corpus.jsonl`: `go test ./internal/script -update`
  writes it. A change here changes both.
- Beside the Go engine's traps below, `rust/attn-script` has these: rquickjs's own
  functions have no frame in a stack trace, so host functions are plain C
  functions. It switches the collector of cycles off, as quickjs-go does by
  default. The stack and compute limits count from the thread that makes the
  runtime, so a thread runs one script.
- QuickJS throws `null`, which a script can catch, when no memory is left for
  an error object, and keeps no record of it. `heap.go` limits the heap in the
  runtime's allocator to see it. Before updating `quickjs-go`, re-verify
  `JSMallocFunctions`, `JSMallocState`, the leading fields of `JSRuntime`, and
  the limit checks in `js_malloc_rt`, `js_calloc_rt`, and `js_realloc_rt`.
- A stopped loop carries the line of the last call or property read before it,
  which can be the wrong line, so a limit names no line.
- `EvalAwait` throws the first unhandled promise rejection (such as a refused
  command inside `forEach(async …)`). Nothing else in the binding surfaces one,
  and `Context.Exception` loses a thrown non-Error value, so a JavaScript
  `catch` reads it.
- The compute limit reads the CPU time of the script's locked OS thread, so
  waiting for an answer costs a script nothing. QuickJS polls the interrupt
  handler once per 10,000 branches/calls and never inside a built-in, so
  commands and `console.log` poll it too.
- `SharedArrayBuffer` memory is outside the heap's count, so the prelude
  removes it: 40 of 16 MB took the child to 667 MB under the 64 MB limit.
- A script can extract the prelude's host functions from a stack trace
  (`Error.prepareStackTrace`, `CallSite.getFunction`) and call them with
  arbitrary arguments. The daemon's side of the pipe authorizes each call.
