The prompt editor's own tests no longer break when the prompt package starts using another package.

The prompt editor rebuilds its catalog by running a small generator from the checkout. Two of its tests do that in a temporary repository, and each copied in a hand-written list of packages. The prompt package began using the settings package, neither list had it, and `main` went red. Refreshing in a real checkout was never broken, because a checkout has every package.

Each test now asks Go which files the generator is built from and copies those, with the repository's own module files. A new import, including one that brings embedded files or an outside module, comes along by itself. The browser test also prints why a refresh failed, where it used to show only an exit status.
