pub fn site(url: &str) -> Option<&str> {
    let scheme = ["https://", "http://"].into_iter().find(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })?;
    let host = &url[scheme.len()..];
    let end = host.find(['/', '\\', '?', '#']).unwrap_or(host.len());
    let plain =
        end > 0 && !host[..end].contains(|c: char| c == '@' || c == '*' || c.is_whitespace());
    plain.then(|| &url[..scheme.len() + end])
}
