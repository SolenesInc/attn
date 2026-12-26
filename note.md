# The switch practice also finds a damaged database

attn's daemon is moving from Go to Rust, and a practice run takes a made-up home from one to the other and back. After every change it compared the rows in the databases, so a damaged index or page could have gone unseen as long as the rows still read well.

Now Go's SQLite runs its integrity check on every database of the home and its outposts each time the practice reads them. Anything but "ok" stops the run and names the fault. On a database whose index was broken on purpose it says:

```
read home.db: the integrity check found 2 faults, the first: row 1 missing from index i
```

This prepares for the next build of the Rust daemon, which compiles SQLite with other settings. No daemon code changes.
