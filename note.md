# Main's module test no longer expects data the Sessions module dropped

The Sessions module used to remember which agent's card was open, under the name `peek`. Its rows now open attn's own agent card, so it keeps no such data. One daemon test still listed `peek` and failed on main; it now lists what the module declares. Nothing changes in the app.
