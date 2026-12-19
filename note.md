Agent edits keep content between `---` dividers. Before, `doc edit`, `seed patch` and a whole-body seed edit could drop a section that opened with `---` and looked like front matter, while reporting success.

Only whole documents are read for front matter now; a passage inside one is always body text.
