Four tests of attn's daemon now find their data on whichever machine runs them.

Attn's test programs can be built on another machine by kiln, the shared build server. Kiln builds in a folder of its own, `/src`. Two test files remembered that folder from the build and looked for their data there. On a machine without `/src`, three of the tests failed before they had tested anything: the ones that check what syncs after machines update attn at different times. The fourth found its example modules only because it is normally started inside the repository.

Both files now ask for the folder when the test runs, as the other tests already do. Nothing in attn itself changes.
