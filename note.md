A link on a seed's page to a moment in one of the seed's own recordings works now. Before, it did nothing: the words were not drawn as a link, and a click said that attn cannot open the file.

A seed's text can name a file kept with the seed by its bare name. A recording's link can also end in `#t=` and a number of seconds:

```text
Watch [the scene](demo.mp4#t=450).

before   the scene            plain words; a click says "attn cannot open demo.mp4#t=450"
after    the scene (a link)   opens demo.mp4 of this seed, at 7:30 in attn's player
```

attn refused every name with a `#` in it as a seed's file. It now leaves off the `#` and what follows before it looks for the file. A file that has `#` in its own name must be written with `%23`, as in any other link.

The jump to 7:30 needs attn's video player, which is on the Mac and off by default. With the player off, or on Linux, the link opens the recording in the system's app, from the start. "Copy link" on it copies the file's path, as for the seed's other files.
