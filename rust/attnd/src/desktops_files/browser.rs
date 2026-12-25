use attn_rt::golang::url::Url;

pub fn validate_browser_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("url is required".into());
    }
    let parsed = Url::parse(raw).map_err(|err| format!("invalid url: {err}"))?;
    if parsed.scheme != "http" && parsed.scheme != "https" {
        return Err("only http and https urls are supported".into());
    }
    if parsed.host.is_empty() {
        return Err("url host is required".into());
    }
    Ok(parsed.to_string())
}
