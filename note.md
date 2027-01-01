## Prove that outside clients search only their own profile

CI on `main` failed on `993f90b7f7`: `session search` is offered to paired MCP clients, and the sweep that holds every such command to its client's profile had no probe for it. This adds the probe. attn itself does not change.

- An agent of each profile now hears a phrase with conversation search on. The client finds its own profile's phrase, and nothing of the other, also when it names that profile. The test first checks that the other profile finds its own message, so an empty answer means something.
- `TestExternalMCPTwoProfileIsolationAndCatalogSweep` failed as in CI before, and passed 10 of 10 after. Asked for a phrase that the client may see, the probe fails as it should.
- One independent reader found nothing.
