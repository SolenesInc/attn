use attn_rt::golang::filepath;

pub fn encode_uri_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

pub fn file_document_uri(host: &str, path: &str) -> String {
    let uri = format!(
        "attn://file/{}",
        encode_uri_component(&filepath::clean(path))
    );
    match host {
        "" => uri,
        host => format!("{uri}?host={}", encode_uri_component(host)),
    }
}

/// A fence that is longer than any run of backticks in the code.
pub fn code_fence(code: &str) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max();
    "`".repeat(longest.unwrap_or_default().saturating_add(1).max(3))
}
