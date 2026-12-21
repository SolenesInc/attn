A module's timed program can now run only while someone is looking. With `when = "shown"` beside `every` in `module.toml`, attn starts its runs only while an app shows a screen of the module in a tile or the sidebar:

```toml
[program.mac]
run   = ["./mac"]
every = "10s"
when  = "shown"
```

A run that comes due while the module is hidden starts as soon as it shows again, and hiding and showing a tile never starts more runs than the interval allows. A title bar's screen does not count. `attn module programs` lists `when`, and gives no next start while a run waits for the module to show. No module uses the line yet, and programs without it run as before. All of it is behind `modules_enabled`.

Two fixes in what the home knows about shown screens came with it:

- After a home restart, an open module tile reports itself again. Before, the app could drop that report when it reconnected before the home had sent the module.
- An app that quits with reports still queued no longer leaves its tiles counted as shown.
