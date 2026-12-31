use attn_protocol::{ModelCall, ModelCallUsdSource};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cost {
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub usd: Option<f64>,
    /// Empty when no model was called.
    pub source: ModelCallUsdSource,
}

fn weakness(source: &ModelCallUsdSource) -> usize {
    match source {
        ModelCallUsdSource::Reported | ModelCallUsdSource::Unrecognized(_) => 0,
        ModelCallUsdSource::Priced => 1,
        ModelCallUsdSource::Unpriced => 2,
    }
}

pub fn cost_of(call: &ModelCall) -> Cost {
    Cost {
        tokens_in: call.tokens_in,
        tokens_out: call.tokens_out,
        usd: call.cost_usd,
        source: call.usd_source.clone(),
    }
}

impl Cost {
    fn used(&self) -> bool {
        self.tokens_in > 0 || self.tokens_out > 0 || self.usd.is_some()
    }

    pub fn plus(&self, other: &Cost) -> Cost {
        if other.source.is_empty() || !self.source.is_empty() && !other.used() {
            return self.clone();
        }
        if self.source.is_empty() || !self.used() {
            return other.clone();
        }
        let source = match weakness(&other.source) > weakness(&self.source) {
            true => &other.source,
            false => &self.source,
        };
        let usd = self.usd.unwrap_or_default() + other.usd.unwrap_or_default();
        Cost {
            tokens_in: self.tokens_in.wrapping_add(other.tokens_in),
            tokens_out: self.tokens_out.wrapping_add(other.tokens_out),
            usd: (*source != ModelCallUsdSource::Unpriced).then_some(usd),
            source: source.clone(),
        }
    }
}
