# A module program that is about to start again now says so

When you push a change to a module, attn ends the module's running program and starts it again on the new files. For a moment the old process has ended and the new one has not started. In that moment attn called the program `stopped`, so the push contradicted itself:

```
started: ["adapter"]   waiting: ["adapter", "sweeper"]
```

`waiting` tells an agent which programs somebody has to start. Here `adapter` was about to start by itself, and only `sweeper`, which had been stopped on purpose, belonged there. `attn module programs` showed the same wrong `stopped`.

Both now treat the program as `starting` until its new process runs:

```
started: ["adapter"]   waiting: ["sweeper"]
```

A program that somebody stopped still says `stopped`.
