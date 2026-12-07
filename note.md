Seed files: a file kept in a seed's folder is now a "seed file" everywhere (CLI, app, prompts, guide, glossary, wire, JSON: `files`, `files_dir`, evidence `file`, note `document`), so "artifact" is free for the page an agent publishes (plot s-177022, D18). Links to repository files, Notebook docs and URLs are "linked documents". The fact `garden.seed.artifact.changed` is now `garden.seed.file.changed`.

A migration renames the stored note and evidence keys and the stored event names. On a copy of a real home database (8,455 seeds, 90,067 notes, 25,411 events), it ran in 9.5 s, including the pre-migration backup, and every seed and note still decodes. The table `garden_seed_artifact_observations`, the folder `seed-artifact-transfers` and the source kind `artifact_transfer` keep their stored names.

![Seed tile Files section on a non-production instance](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4d3f5bc761e8a890a58b2a531e139353060146563ee6d69f1b1e91c6f53933e1.png)
