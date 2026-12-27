The daemon in the next public Linux release is about 110 MB instead of 165, and 50 MB instead of 67 to download. Before today it was 116.

The daemon became 23 crates today so that a small fix compiles in seconds. That had a price in the public build: many library functions are generic, and at the compiler's highest speed setting each of the 23 crates makes its own copy of them.

```mermaid
flowchart LR
  A["One crate<br/>116 MB"] --> B["23 crates, each with<br/>its own copies<br/>165 MB"]
  B --> C["Crates share the copies<br/>126 MB"]
  C --> D["The linker optimizes the<br/>whole program at once<br/>110 MB"]
```

Two settings of the public build change. The daemon's crates now compile for size, which is also what makes the compiler share the copies between crates. The last step then optimizes the program as a whole instead of crate by crate. The first setting alone was small enough, but took about 6% more CPU while 16 agents wrote at once. With both, repeated runs found no such difference.

- **Speed:** start, idle and typing are as before. Against the build before this change, a note on a seed reaches the app about 0.1 ms later. Against the daemon from before the split, nothing measured is slower.
- **Build time:** 11 minutes on 16 threads, where the single crate took 18.
- **Not measured:** the arm64 program. It gets the same settings.

The build you install from a checkout, and the one in the Mac app, keep their settings.
