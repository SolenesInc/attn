# The Rust tests pass on a Mac again

The Rust job on macOS had been red since the first landing of `attn-foundation`. Only a test was wrong. The code that follows links is unchanged and answers as Go does.

The test asks where a path leads that climbs two folders above its own temporary folder and then names `x`. The answer was meant to be "no such file". On Linux it is. On a Mac, that place holds a folder named `X`, and a Mac's disk takes `x` and `X` for the same name:

```
/private/var/folders/…/T/.tmpAbc    the test's folder
/private/var/folders/…/X            what ../../x finds on a Mac
```

The path now ends in a name that no machine has. The test passes on Linux and on a Mac.
