# The prompt editor can refresh again

The prompt editor's "Refresh Go definitions" builds `cmd/promptgen` from the prompt package alone. The landing before this one (`f6bc2a546a`) made `promptgen` also print the expected values for the Rust prompts, which needs three more packages. The editor's two tests turned red on main.

Those values now have a command of their own, `cmd/promptgen/rustvalues`, and `promptgen` is as it was. `make generate-prompts` and `make check-prompts` run both, so nothing changes for someone who edits a prompt.
