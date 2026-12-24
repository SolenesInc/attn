Building attn's Linux programs on a Mac works again, and with it the outpost builds that `make install` prepares and the updates of outposts that follow the source.

Such a build first writes the prompt files with two small Go programs, which have to run on the machine that builds. Since bf56c4f266 the second one, which writes the prompt values that the Rust tests compare with, was built for the target machine instead. The build then stopped with:

```
go run ./cmd/promptgen/rustvalues
fork/exec …/rustvalues: exec format error
make: *** [Makefile:683: generate-prompts] Error 1
```

Both programs, and their checks in `make check-prompts`, are now built for the building machine whatever the target is.
