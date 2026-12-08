Brings the unflagged Edit-mode rendering and annotation parity slice to the Notebook editor (`notebook`, editor tiles, and pinned markdown tiles in Edit mode):

- **Syntax-highlighted fenced code blocks** using GitHub Default Dark/Light token colors (`OnceLock`-cached `SyntaxTheme`), `O(1)` block spans, and a 128 KiB / 16-block LRU highlight cache skipping unknown languages.
- **GitHub-flavored alerts** (`> [!NOTE]`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`) drawn with a tinted band and 3 px left rail across every alert line; the `[!TYPE]` line collapses to its icon and title outside the caret and expands to raw source when focused.
- **Footnotes** with numeric `[^id]` references as superscript digits, named `[^id]` references as quiet `[id]` labels, and `[^id]:` definitions as `id:` labels (handling adjacent `[^1][^2]` and `[^1][link](url)`), expanding to raw markers on the caret's line.
- **Inline annotation parity** sharing the document's `attn://file/<path>` draft with Read mode: amber comment/label washes, red deletion wash + strikethrough, accent focus glow, left-edge indicator on collapsed GFM tables holding marks, incremental edit-carried `AnnotationCache` keyed by `(Source, draft.revision)`, full selection toolbar (`Delete`, `Comment`, `Quick label` picker, and 3 promoted labels above `Refine` on live notes), caret-in-mark inspection card with `Remove`, `Notes <n>` drawer reveal in Edit mode, and popped-out tile focus retention (`controls_keep_focus` / `focus_leaves_with_its_control`).

Extending `livedoc` co-writing outside `notebook.root` and retiring the plain-markdown reader remain deferred to a later `feature(...)`-gated landing. Live-verified on an isolated instance (`IDLE_CPU_TICKS_DELTA=0` over a 5 s quiet window).

![Edit mode rich rendering with alerts, syntax highlighting, footnotes, and inline marks](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aa18b6f93d8ae7dc0fc1c2fc2999160c2704e3623a492474a3b0207ae5423e0c.png)
![Selection toolbar and Quick labels picker in Edit mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/990b5017f343c5599338565e9f0ffb2b89eea2bbc3f9139a06f90168e31afb43.png)
![Expanded alert source when caret enters the header line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ec433add1c0ec0894fc3af81bccee2dff84c47b9ae02913451ab0c35b619873f.png)
![Caret-in-mark inspection card with Remove and focus glow](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9396fc867aa077e3cbb35749375b6c6badb8665dccbe714151e030454d8608bb.png)
![Shared batch draft rendered identically in Read mode](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7a741799261111e05d5b5a69cd10a2d7b360f8677aedd6f7b13b04ade830c8ed.png)
