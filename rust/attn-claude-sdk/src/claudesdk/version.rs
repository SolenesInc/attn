/// The SDK release the port mirrors and the CLI it pairs with. They equal internal/sdkparity/corpus/pin.json.
pub const PINNED: Pin = Pin {
    sdk: "0.3.356",
    cli: "2.1.356",
};
/// The oldest CLI attn drives.
pub const FLOOR: &str = "2.1.349";

pub const STATE_SCHEMA: i64 = 1;

pub struct Pin {
    pub sdk: &'static str,
    pub cli: &'static str,
}
