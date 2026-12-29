# buildahead

`buildahead`, the builder, fills the build store of a spare Linux machine with
the install builds of the newest main, so `make` on another machine can fetch
them instead of compiling. It starts a build only while other programs use less
than half a core and enough memory and disk space are free. It stops within
seconds when others need the CPU, or when memory or disk space runs short.
`buildahead --help` lists its options.

## Run it as a service

The service needs git, a C compiler, rustup, Go and Zig on its `PATH`, in the
versions that building attn from source takes. The Rust toolchain itself goes
below the builder's folder.

Build the builder on the machine that runs it, because a program from a system
with a newer glibc does not start on an older one. This needs Blood, and Clang
16 or later.

```bash
./scripts/blood build buildahead.main -o buildahead
sudo install buildahead /usr/local/bin/buildahead
```

Give the service a user that owns the folder and has no other rights, because it
runs whatever main contains:

```ini
[Service]
User=attn-builder
Environment=PATH=/usr/local/bin:/usr/bin:/bin
ExecStart=/usr/local/bin/buildahead \
  --repository https://github.com/SolenesInc/attn \
  --folder /var/lib/attn-builder \
  --program rust-attnd:x86_64-unknown-linux-gnu \
  --program attn:x86_64-unknown-linux-gnu \
  --program attn-pty-host:x86_64-unknown-linux-gnu
Nice=19
IOSchedulingClass=idle
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

To compile link kits for Apple Silicon Macs without Apple's SDK, pass
`--program rust-attnd:aarch64-apple-darwin` for `attnd`. For the Mac app, also
pass `--program attn-app:aarch64-apple-darwin`,
`--program attn-cef-helper:aarch64-apple-darwin`, and
`--program attn-module-check:aarch64-apple-darwin`. `buildahead` builds each
`--program` in the order given. On the Mac, `make` fetches each kit, attaches
`attn-notebook-sync` to `attnd`, and links each program locally.

The store is then `/var/lib/attn-builder/cache/attn/rust-builds`. The journal
says what was built and how long it took, why the builder waits, and why it
stopped a build. The output of the last program it built is in `build.log` in
the folder.
