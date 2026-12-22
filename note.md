Undoing a change to a module now also puts the old files back into its folder, so the folder and what runs stay the same. `attn module undo <module> --to <version>` runs any version, forward as well as back, and `attn module restore` no longer deletes your versions. Files attn is about to write over are kept first, also when they had a problem.

A module's versions share the files they have in common. Ten versions of Glance that each change one small file take 233 KB instead of 2 MB. Modules are still behind the experimental setting `modules_enabled`.
