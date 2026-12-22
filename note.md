A module can now declare events, such as "a file was selected", and `attn tile wait <tile> <event>` waits for one and prints its value. Agents can wait the same way from a script. It is experimental, behind `tile_calls_enabled`.

The tile id that a module's program hears is now the tile's full name, `<desktop id>/<tile id>`, so an event can be about one of two tiles that show the same screen.
