use attn_rt::KeyedOrder;

/// The commands that reach the terminals of one machine over its bridge: the machine, empty for the home, and the terminal.
pub type BridgeOrder = KeyedOrder<(String, String)>;
