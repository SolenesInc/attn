mod sanitize;
mod window;

pub use sanitize::*;
pub use window::*;

use crate::prompts::render_text;

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub state: String,
    pub state_reason: String,
    pub window: String,
    pub previous: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rendered {
    pub system: String,
    pub user: String,
}

pub fn render(input: &Input) -> Rendered {
    let values = [
        ("state", &input.state[..]),
        ("state_reason", &input.state_reason),
        ("previous", &input.previous),
        ("window", &input.window),
    ];
    Rendered {
        system: render_text("activity", "system", &[]),
        user: render_text("activity", "user", &values),
    }
}
