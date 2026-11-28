`attnd` now builds without DWARF debug info, which was about half of the released Linux binary (51.8 MB of 102.2 MB in v0.16.0) and 19.2 MB of the macOS one. Panic tracebacks and pprof are unaffected; attaching delve or gdb to a shipped `attnd` no longer resolves source lines.

Also deletes `app/src/types/`, 32k lines of generated TypeScript left over from the Tauri app that nothing read or regenerated.
