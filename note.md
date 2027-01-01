attn's Blood tools run on the Blood version that attn pins, whichever version the machine has as its default.

Today Blood was updated to 0.0.30 on the development machines. That version refuses a checkout that pins an older one, and attn pins 0.0.26, so the first step of every landing stopped:

```
blood: ./workspace.blood pins Blood 0.0.26, which is older than the minimum allowed checkout pin 0.0.30; raise the pin, or set BLOOD_TOOLCHAIN=0.0.26
```

Every tool, check and generator written in Blood starts through `scripts/blood`. That script now reads the version from `workspace.blood` and asks Blood for exactly that one. When the machine lacks the version, the script installs it beside the others and leaves the machine's default as it was:

```
$ ./scripts/blood check surfacegen.main      # a machine with only 0.0.30
blood: downloading toolchain 0.0.26 (linux-x86_64) from anomalyco/blood...
ok: check
```

Offline, it stops with `cannot install toolchain 0.0.26 while offline`. To try another version, set `BLOOD_TOOLCHAIN` or `BLOOD` yourself, and the script uses that.

The pin stays at 0.0.26. A Blood update on a machine no longer changes what attn's checks run, so raising the pin is a change to attn of its own.
