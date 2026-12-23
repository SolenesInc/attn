pub(crate) fn version() -> &'static str {
    stamp(option_env!("ATTN_BUILD_VERSION"))
}

pub(crate) fn commit() -> &'static str {
    stamp(option_env!("ATTN_BUILD_GIT_COMMIT"))
}

pub(crate) fn time() -> &'static str {
    stamp(option_env!("ATTN_BUILD_TIME"))
}

fn stamp(value: Option<&'static str>) -> &'static str {
    value.filter(|v| !v.is_empty()).unwrap_or("unknown")
}
