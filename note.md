`make check-rust` now blocks three regressions across `rust/` in about 0.36 seconds: item-level `#[expect(clippy::disallowed_methods)]` attributes, unlisted high-risk waivers, and internal error-string matching outside explicit external-boundary or tracked-debt functions.

Every previously `fn`-, `impl`-, or module-level `clippy::disallowed_methods` waiver in production Rust (70 attributes across 39 files) now sits on the single statement or expression calling the disallowed method, so other calls inside the same function stay checked by Clippy. Three remaining internal error-string checks — `err.to_string() == STOPPING` in delegation waiting, `why == ASK_GONE` when dismissing asks from a phone, and `why == png::CUT_SHORT` when streaming PNG headers — now branch on typed `WaitEnded::Stopping`, `AnswerError::Gone`, and `png::Error::CutShort` variants instead.

### How the guard works

The Rust lexer and production file walker live in a shared Blood library (`blood/rustlex`) used by both `blood/silentdrops` and the new `blood/rustguards`. On every `make check-rust` run, `rustguards` walks production `.rs` files (skipping comments, strings, raw strings, char literals, `#[cfg(test)]` items, and external test modules) and enforces two shrinking TSV inventories:

```mermaid
flowchart LR
    Src["Production rust/ files"] --> Lex["blood/rustlex"]
    Lex --> W["Waiver scan"]
    Lex --> E["Error-text scan"]
    W --> Item["Fail on fn/impl/mod/trait or inner disallowed_methods"]
    W --> WTSV["Check against rust/waivers.tsv (file, method_family)"]
    E --> ETSV["Check against rust/error-parse-allows.tsv (file, function)"]
    WTSV --> Ratchet["Fail on unlisted additions and stale rows"]
    ETSV --> Ratchet
```

- `rust/waivers.tsv` tracks 87 `(file, method_family)` entries covering the seven high-risk families (`publish_fact`, `publish_to`, `ws_clients`, `checkout_bypass`, `spawn_thread`, `sync_fs`, `db_open`). Any unlisted waiver fails with the file, line, and safe wrapper to use; removing the last waiver for a row makes that row fail until deleted.
- `rust/error-parse-allows.tsv` tracks 13 `(file, function)` entries — 12 external-boundary or mixed-version compatibility parsers plus 1 tracked internal-debt entry (`delegation_failure_code`, seed `s-ebvjxj`). Keying by enclosing function prevents a new internal matcher from hiding inside an already-allowlisted file.

```text
$ ./scripts/blood run --release rustguards.main
rustguards: checked 2106 files under rust (87 waiver keys, 13 error-parse keys), 0 violations
```

| Measurement | Tree | Wall-clock time |
|---|---|---|
| `./scripts/blood run --release rustguards.main` (3 warm runs on `ai-sandbox`) | 2,106 prod `.rs` files under `rust/` | 370–413 ms (<1 s) |

### Trade-off and boundary

The error-text scan is purely syntactic: it catches direct error-receiver string methods, error-text equality checks (including `Err(name)` compared to string literals or module-qualified upper-case constants such as `png::CUT_SHORT`, while ignoring PascalCase type-associated constants like `Errno::EXIST`), single-hop `let` bindings from error text or process output, and `message` substring checks inside `*failure*`/`*error*` functions. Passing an error string across a function boundary as a generic `&str`, comparing `self.to_string()` with another error's `to_string()` (as in `InputError::is_target_working`), multi-hop local re-aliasing, regex matching, or matching non-error-named command-output locals is outside the scan; `DisplayReason` and typed errors carry the compile-time guarantee.
