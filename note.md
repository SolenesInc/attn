A module's command can now declare the types of its arguments and of its result in `module.toml` (`args` and `result` on `[command.<name>]`). attn checks the arguments before the program sees them, checks the program's answer, and returns it from `attn module run` and from `attn.run` in a screen. A module can now draw rows that its own program reads, such as a table of 150,000 rows that asks for a page as the person scrolls.

- **`read` commands run without a press.** A screen can run one from a scroll, a timer or a frame, and an agent can run one in `attn_record`, also on an outpost. Commands that record or act, and attn's own commands, still need the person's press, or `attn_do` from an agent.
- **Repeating a run id is safe.** attn saves the result of a record or act run, and the same run id gives the same result with no second run. It does not save `read` runs, because a scrolling table makes several a second.
- **A looser version waits for the person.** When a new version changes a command from `act` to `read`, or adds a caller, that command does not run until the person starts the program again.

Trade-off: a screen past its drawing budget still gets a turn to draw an answer, at most one each 100 ms. Without that turn, the table showed blank rows for up to 5 s.

Existing modules keep working. Modules are behind `modules_enabled`.

![A module's table after a scroll through 150,000 rows](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e5fdfdcde09334f75f543b632dc1f95c558ed5465e742fdf3c54985429fc6ac2.png)
![A screen's commands refused without a press](https://land-feed.caketroll.cloud/m/SolenesInc/attn/30f36c444e28e15523bfe407a2cde5c802f76d84a80a2a29a4b325cd558ef758.png)
