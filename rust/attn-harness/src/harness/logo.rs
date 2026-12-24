use attn_rt::golang::float;

use crate::digest;

/// Nine times the largest built-in logo's body, Antigravity's at 7,040 bytes.
pub const MAX_LOGO_BODY: usize = 64 << 10;

/// The body of an SVG picture, and the side of the square it is drawn in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Logo {
    pub view: f64,
    pub body: String,
}

impl Logo {
    pub fn new(view: f64, body: impl Into<String>) -> Result<Logo, String> {
        let body = body.into();
        if !view.is_finite() || view <= 0.0 {
            let shown = match view {
                f64::INFINITY => "+Inf".into(),
                f64::NEG_INFINITY => "-Inf".into(),
                view => float(view),
            };
            return Err(format!(
                "a logo's view must be a positive number, not {shown}"
            ));
        }
        if body.len() > MAX_LOGO_BODY {
            return Err(format!(
                "a logo's body is {} bytes, over the {} KiB limit",
                body.len(),
                MAX_LOGO_BODY >> 10
            ));
        }
        Ok(Logo { view, body })
    }

    /// Empty for no logo.
    pub fn hash(&self) -> String {
        if *self == Logo::default() {
            return String::new();
        }
        digest(&format!("{}\n{}", float(self.view), self.body), 16)
    }
}
