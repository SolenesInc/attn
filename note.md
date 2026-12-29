Installing attn on an Apple Silicon Mac can now skip compiling the Mac app too,
not only `attnd`. A spare Linux machine running `buildahead` compiles link kits
for the app (`attn-app`), its Chromium helper (`attn-cef-helper`), and the
module checker (`attn-module-check`) without Apple's SDK. When `make install`
runs on the Mac, the app bundle script fetches each kit from the remote build
store and links it against Apple's frameworks locally.

```mermaid
flowchart LR
  subgraph Linux["Linux builder (buildahead)"]
    compile["Compile Rust and C++ for macOS"]
    capture["Link-kit wrapper captures inputs and flags"]
    store[("Far build store (*.link-kit.tar.gz)")]
    compile --> capture --> store
  end
  subgraph Mac["Apple Silicon Mac (make install)"]
    fetch["Build store fetches kit by input hash"]
    link["Apple ld links against macOS SDK"]
    bundle["Bundle, embed Chromium, sign, install"]
    fetch --> link --> bundle
  end
  store -- "ssh tar stream" --> fetch
```

### How it works

The Rust build store (`scripts/lib/rust-build-store.sh`) now carries recipes for
the three Mac app programs in the `source` profile by default, and
`scripts/build-app-instance.sh` asks the store for them instead of running
`cargo build` directly. Test runners and the landing gate keep passing the
`debug` profile, which never asks the remote store.

Two cross-compilation snags had to be solved so the Linux builder matches a Mac.
First, Zig's `zig c++` wrapper disables libc++ vendor availability annotations
by default, which causes LLVM 22's headers to emit calls to
`std::__1::__hash_memory`, a symbol Apple's `libc++.1.dylib` does not export.
Enabling `_LIBCPP_HAS_VENDOR_AVAILABILITY_ANNOTATIONS=1` in the Mac C++
compiler wrapper (`scripts/rust-mac-cxx.sh`) keeps the inline hash path for
macOS 11.0, so Luau and the rest of the app link cleanly with no shim. Second,
binary crates with C build scripts pass `-L <dir> -l<name>` to the linker; the
link-kit wrapper now resolves those static archives into the kit while still
stripping host `-L` paths. The store also strips macOS AppleDouble (`._*`)
metadata from `libghostty-vt` inputs and unsets `CI` during builds so Linux,
macOS, and CI compute the same store keys.

Bundle layout, code signing, and the Chromium framework are unchanged. The
builder compiles each configured `--program` sequentially so `attnd` and the
app do not compete for memory.

### Install time with no local Rust compilation

Measured on an Apple Silicon Mac running `make install INSTANCE=c12kit` with
`ATTN_RUST_ATTND_PROFILE=release`, `ATTN_BUILD_STORE=lynx:...`, an empty local
Rust build store, and `RUSTC` replaced with a failing stub (0 `rustc` calls).
The plan budgeted 2 minutes (120 s). A named instance install does not build
Linux fleet outposts (`FLEET_PLATFORMS` is empty); in a production install,
Linux outpost fetches run beside the app build.

| Part | Cold notebook-sync | Warm notebook-sync |
| --- | ---: | ---: |
| Code-sign lookup and promptgen | 2.9 s | 1.3 s |
| `rust-attnd` fetch, sync attach, and link | 23.5 s | 18.5 s |
| Verify and stamp `attnd` | 7.5 s | 4.8 s |
| `attn` CLI fetch and link | 0.8 s | 0.8 s |
| `attn-pty-host` fetch and link | 0.9 s | 1.0 s |
| App script setup | 9.6 s | 10.4 s |
| `attn-app` fetch and link | 11.8 s | 15.9 s |
| `attn-module-check` fetch and link | 6.4 s | 8.9 s |
| `attn-cef-helper` fetch and link | 0.6 s | 0.6 s |
| Bundle, Chromium framework, stamp, and sign | 4.7 s | 6.4 s |
| Install and start daemon | 6.8 s | 6.6 s |
| **Total** | **75.5 s** | **75.2 s** |

### Visual comparison in the macOS VM

Both apps below come from the same commit and run in the headless macOS VM.
First, a terminal tile running a command in the Linux-built, Mac-linked app:

![Linux-built Mac-linked terminal](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9230a12c0f1038e81550e6b7d3170cd9500a417380e976182a47c30c8bcedfd0.png)

Next, the same terminal command in the app compiled natively on a Mac:

![Mac-native terminal](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eaa7ca0c1e6dbf75dec778582a5203bb3e10a840f9e945a55ee4752f80355617.png)

Below is a Chromium browser tile (backed by the Linux-built, Mac-linked
`attn-cef-helper` under the macOS Seatbelt sandbox) rendering a page and
evaluating JavaScript:

![Linux-built Mac-linked Chromium browser](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dccfd9fbeb8300a77bcfaa5fe739f63f5b70b112b0fb5d9ccabb8059f9a37776.png)

And the same Chromium browser tile in the Mac-native build:

![Mac-native Chromium browser](https://land-feed.caketroll.cloud/m/SolenesInc/attn/785524a0416e1b3e3bf842e0a8f4d98ed80fda366efa2ebe7c2241db5807eb93.png)
