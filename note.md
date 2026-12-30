`attn`'s Rust build store now keeps worker names and cache/build attribution across both the current `kiln` progress lines and the upcoming `Kiln`-prefixed output format (`s-g0r8zq`).

Previously, the build store only recognized `Building on <worker>` and `Kept result of the same build on <worker>`, and extracted the first whitespace-delimited token after the prefix. When `kiln` moves to `Kiln`-prefixed status lines, build summaries would have lost worker attribution and duplicated the route line in stderr.

`kiln_parse_route_line` in `scripts/lib/rust-build-store.sh` now matches all four agreed route lines after stripping ANSI escape codes and leading spaces, requiring `<worker>` to be a single whitespace-free word at the end of the line:

| Generation | Route line | Summary |
| --- | --- | --- |
| Current | `Building on <worker>` | `kiln build (<worker>)` |
| Current | `Kept result of the same build on <worker>` | `kiln cache (<worker>)` |
| New | `Kiln Building on <worker>` | `kiln build (<worker>)` |
| New | `Kiln Using cached build from <worker>` | `kiln cache (<worker>)` |

Every other `Kiln` line—waiting, leaving a worker, `Kiln Building locally. <reason>`, version notices, or lines with trailing text—passes through verbatim with ANSI color preserved. After a worker reassignment, the last matched route line wins:

```text
# kiln stderr (PTY, color enabled)
        Kiln Building on lynx
        Kiln Leaving lynx. Reassigning.
        Kiln Waiting for a worker.
        Kiln Using cached build from oma
warning: unused variable `x`
        Kiln Server 0.2.0 is newer. Run kiln update.

# rust-build-store.sh provide attn stderr
  attn               building on lynx…
        Kiln Leaving lynx. Reassigning.
        Kiln Waiting for a worker.
warning: unused variable `x`
        Kiln Server 0.2.0 is newer. Run kiln update.
  attn               kiln cache (oma) · 0s
```

The legacy patterns stay only until every `kiln` client on Victor's machines emits the new format.
