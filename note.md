# The module checker builds from its own inputs again

Main's App acceptance build stopped since 4b2ab63332: `attn-module-check read files outside its input roots`. That landing made `attn-tile` use the `attn-values` crate, and the checker's recipe in the build store did not name the crate.

- The recipe now names `attn-values` and its workspace manifest.
- The build store's test checks that an edit to `attn-values` gives the checker a new key. The test fails with the old recipe.
- The landing gate could not see this: it builds through kiln, which does not check which files a build reads.

**Checked on Linux, compiling locally (`KILN=local`)**

| Profile | Before | After |
|---|---|---|
| debug | the same refusal as CI | builds |
| source, as CI uses | not run | builds |

The roots of the other recipes were compared with what each one compiles. None misses `attn-values`.
