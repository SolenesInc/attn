use super::{Options, value_flag};

pub(super) fn argv_fallback_model(o: &Options) -> Vec<String> {
    match o.fallback_model.as_deref() {
        Some(model) if !model.is_empty() => value_flag("--fallback-model", model),
        _ => Vec::new(),
    }
}
