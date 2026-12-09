# Tell agents an ask's pictures open in a gallery

Guidance only. The ask reference, `attn ask --help` and a session's launch instructions gain four sentences on the picture bullet, and one on the artifact bullet:

> Show each screenshot and each GIF as its own picture, unchanged. The user opens the ask's pictures in a gallery, both in the app and on the phone. In the gallery, the user can step between pictures and show two together with one zoom, pan, and clock. For a GIF, the user can play, pause, slow to 0.1x, and step frame by frame. Do not join screenshots into one picture, slow a GIF, or cut a GIF into frames.

> Do not put screenshots or GIFs that you already have in an artifact.

The gallery landed in the app in 5c9ee3d1c and on the phone in 149516888. The second sentence sits in the artifact bullet, so a session's launch instructions name no artifact while `artifacts_enabled` is off.

Eval (D34, 3 models × 3 reps per cell, shell form and MCP form, built from this text on a non-production instance):

| Scenario | MCP form | Shell form |
|---|---|---|
| Two screenshots | 9/9 | 9/9 |
| Two GIFs | 9/9 | 8/9 |
| Layouts to try (artifact) | 9/9 | 9/9 |

Every ask with pictures carried them as they were (35 of 35). The one miss was a shell write that the eval harness denied; the agent had drafted an ask with both GIFs unchanged.

Reviewed by two Sonnet readers (verify-docs and an adversarial read): no P0 or P1 after the artifact clause moved.
