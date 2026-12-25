//! Go's net/url: what it accepts, what it refuses, and how it writes an address back.

use std::net::Ipv6Addr;

use super::quote;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub opaque: String,
    pub user: Option<UserInfo>,
    /// Without its escapes, so not always text.
    pub host: Vec<u8>,
    /// Without its escapes, so not always text.
    pub path: Vec<u8>,
    raw_path: String,
    pub raw_query: String,
    force_query: bool,
    pub fragment: Vec<u8>,
    raw_fragment: String,
    omit_host: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserInfo {
    username: Vec<u8>,
    password: Option<Vec<u8>>,
}

impl UserInfo {
    pub fn named(username: &str) -> UserInfo {
        UserInfo {
            username: username.into(),
            password: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Path,
    Segment,
    Host,
    Zone,
    User,
    Query,
    Fragment,
}

fn must_escape(byte: u8, part: Part) -> bool {
    let also: &[u8] = match part {
        Part::Path => b"$&+,/:;=@",
        Part::Segment => b"$&+:=@",
        Part::Host | Part::Zone => b"!\"$&'()*+,:;<=>[]",
        Part::User => b"$&+,;=",
        Part::Query => b"",
        Part::Fragment => b"!$&()*+,/:;=?@",
    };
    !(byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || also.contains(&byte))
}

fn escape(text: &[u8], part: Part) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text {
        match byte {
            b' ' if part == Part::Query => escaped.push('+'),
            byte if must_escape(*byte, part) => escaped.push_str(&format!("%{byte:02X}")),
            byte => escaped.push(char::from(*byte)),
        }
    }
    escaped
}

pub fn query_escape(text: &str) -> String {
    escape(text.as_bytes(), Part::Query)
}

/// Go's url.PathEscape: a text as one part of a path.
pub fn path_escape(text: &str) -> String {
    path_escape_bytes(text.as_bytes())
}

/// `path_escape` of a name that may be no text, as one on the disk.
pub fn path_escape_bytes(name: &[u8]) -> String {
    escape(name, Part::Segment)
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

fn unescape(text: &str, part: Part) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();
    let refused = |at: usize| {
        let shown = String::from_utf8_lossy(&bytes[at..bytes.len().min(at + 3)]);
        format!("invalid URL escape {}", quote(&shown))
    };
    let mut plain = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'%' {
            let digit = |at: usize| bytes.get(at).copied().and_then(hex);
            let (Some(high), Some(low)) = (digit(i + 1), digit(i + 2)) else {
                return Err(refused(i));
            };
            let (value, percent) = (high << 4 | low, &bytes[i..i + 3] == b"%25");
            if part == Part::Host && high < 8 && !percent {
                return Err(refused(i));
            }
            if part == Part::Zone && !percent && value != b' ' && must_escape(value, Part::Host) {
                return Err(refused(i));
            }
            plain.push(value);
            i += 3;
            continue;
        }
        if matches!(part, Part::Host | Part::Zone) && byte < 0x80 && must_escape(byte, part) {
            let shown = quote(&char::from(byte).to_string());
            return Err(format!("invalid character {shown} in host name"));
        }
        plain.push(match byte {
            b'+' if part == Part::Query => b' ',
            byte => byte,
        });
        i += 1;
    }
    Ok(plain)
}

/// The bytes that a part of a path stands for.
pub fn path_unescape(text: &str) -> Result<Vec<u8>, String> {
    unescape(text, Part::Path)
}

fn valid_encoded(text: &str, part: Part) -> bool {
    text.bytes()
        .all(|byte| b"!$&'()*+,;=:@[]%".contains(&byte) || !must_escape(byte, part))
}

fn split_scheme(url: &str) -> Result<(&str, &str), String> {
    for (i, byte) in url.bytes().enumerate() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' if i > 0 => {}
            b':' if i == 0 => return Err("missing protocol scheme".into()),
            b':' => return Ok((&url[..i], &url[i + 1..])),
            _ => break,
        }
    }
    Ok(("", url))
}

fn valid_port(port: &str) -> bool {
    port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
}

fn parse_host(scheme: &str, host: &str) -> Result<Vec<u8>, String> {
    let bad_port = |port: &str| format!("invalid port {} after host", quote(port));
    match host.rfind('[') {
        Some(0) => {}
        Some(_) => return Err("invalid IP-literal".into()),
        None => {
            if let Some(first) = host.find(':') {
                let last = host.rfind(':').unwrap_or(first);
                let web = matches!(scheme, "http" | "https");
                let port = &host[if web { first } else { last }..];
                if !valid_port(port) {
                    return Err(bad_port(port));
                }
            }
            return unescape(host, Part::Host);
        }
    }
    let end = host.rfind(']').ok_or("missing ']' in host")?;
    let (name, port) = (&host[1..end], &host[end + 1..]);
    if !valid_port(port) {
        return Err(bad_port(port));
    }
    let name = match name.find("%25") {
        Some(zone) => [
            unescape(&name[..zone], Part::Host)?,
            unescape(&name[zone..], Part::Zone)?,
        ]
        .concat(),
        None => unescape(name, Part::Host)?,
    };
    let shown = String::from_utf8_lossy(&name);
    let (address, zone) = shown
        .split_once('%')
        .map_or((&*shown, None), |(address, zone)| (address, Some(zone)));
    if shown.parse::<std::net::Ipv4Addr>().is_ok() {
        return Err("invalid IP-literal".into());
    }
    if address.parse::<Ipv6Addr>().is_err() || zone == Some("") {
        return Err(format!(
            "invalid host: ParseAddr({}): unable to parse IP",
            quote(&shown)
        ));
    }
    Ok([b"[", &name[..], b"]", port.as_bytes()].concat())
}

fn parse_user(user: &str) -> Result<UserInfo, String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "-._:~!$&'()*+,;=%@".contains(c);
    if !user.chars().all(allowed) {
        return Err("net/url: invalid userinfo".into());
    }
    let (username, password) = match user.split_once(':') {
        Some((username, password)) => (username, Some(password)),
        None => (user, None),
    };
    Ok(UserInfo {
        username: unescape(username, Part::User)?,
        password: password
            .map(|password| unescape(password, Part::User))
            .transpose()?,
    })
}

fn resolve_path(base: &str, reference: &str) -> String {
    let full = match reference {
        "" => base.to_string(),
        rooted if rooted.starts_with('/') => rooted.to_string(),
        relative => {
            let folder = base.rfind('/').map_or(0, |slash| slash + 1);
            [&base[..folder], relative].concat()
        }
    };
    if full.is_empty() {
        return full;
    }
    let (mut path, mut first) = (String::from("/"), true);
    for part in full.split('/') {
        match part {
            "." => first = false,
            ".." => {
                path.truncate(path[1..].rfind('/').map_or(1, |slash| slash + 1));
                first = path.len() == 1;
            }
            part => {
                if !first {
                    path.push('/');
                }
                path.push_str(part);
                first = false;
            }
        }
    }
    if full
        .rsplit('/')
        .next()
        .is_some_and(|last| matches!(last, "." | ".."))
    {
        path.push('/');
    }
    if path[1..].starts_with('/') {
        path.remove(0);
    }
    path
}

impl Url {
    /// Refuses with the text of Go's url.Error.
    pub fn parse(text: &str) -> Result<Url, String> {
        let (address, fragment) = text.split_once('#').unwrap_or((text, ""));
        let mut url = Url::parse_address(address)
            .map_err(|err| format!("parse {}: {err}", quote(address)))?;
        url.fragment = unescape(fragment, Part::Fragment)
            .map_err(|err| format!("parse {}: {err}", quote(text)))?;
        if fragment != escape(&url.fragment, Part::Fragment) {
            url.raw_fragment = fragment.into();
        }
        Ok(url)
    }

    fn parse_address(text: &str) -> Result<Url, String> {
        if text.bytes().any(|byte| byte < b' ' || byte == 0x7f) {
            return Err("net/url: invalid control character in URL".into());
        }
        let mut url = Url::default();
        if text == "*" {
            url.path = b"*".into();
            return Ok(url);
        }
        let (scheme, mut rest) = split_scheme(text)?;
        url.scheme = scheme.to_ascii_lowercase();
        match rest.split_once('?') {
            Some((before, "")) => (rest, url.force_query) = (before, true),
            Some((before, query)) => (rest, url.raw_query) = (before, query.into()),
            None => {}
        }
        if !rest.starts_with('/') {
            if !url.scheme.is_empty() {
                url.opaque = rest.into();
                return Ok(url);
            }
            if rest
                .split('/')
                .next()
                .is_some_and(|part| part.contains(':'))
            {
                return Err("first path segment in URL cannot contain colon".into());
            }
        }
        if rest.starts_with("//") && (!url.scheme.is_empty() || !rest.starts_with("///")) {
            let authority = &rest[2..];
            let end = authority.find('/').unwrap_or(authority.len());
            let (authority, path) = authority.split_at(end);
            rest = path;
            let (user, host) = match authority.rsplit_once('@') {
                Some((user, host)) => (Some(user), host),
                None => (None, authority),
            };
            url.host = parse_host(&url.scheme, host)?;
            url.user = user.map(parse_user).transpose()?;
        } else if !url.scheme.is_empty() && rest.starts_with('/') {
            url.omit_host = true;
        }
        url.path = unescape(rest, Part::Path)?;
        if rest != escape(&url.path, Part::Path) {
            url.raw_path = rest.into();
        }
        Ok(url)
    }

    /// The address that `reference` stands for in a document at this address.
    pub fn resolve_reference(&self, reference: &Url) -> Url {
        let mut url = reference.clone();
        if reference.scheme.is_empty() {
            url.scheme = self.scheme.clone();
        }
        let names_host = !reference.host.is_empty() || reference.user.is_some();
        if !reference.scheme.is_empty() || names_host {
            url.set_path(&resolve_path(&reference.escaped_path(), ""));
            return url;
        }
        let bare = reference.path.is_empty();
        if bare && !reference.force_query && reference.raw_query.is_empty() {
            url.raw_query = self.raw_query.clone();
            if reference.fragment.is_empty() {
                url.fragment = self.fragment.clone();
                url.raw_fragment = self.raw_fragment.clone();
            }
        }
        if bare && !self.opaque.is_empty() {
            url.opaque = self.opaque.clone();
            return url;
        }
        url.host = self.host.clone();
        url.user = self.user.clone();
        url.set_path(&resolve_path(
            &self.escaped_path(),
            &reference.escaped_path(),
        ));
        url
    }

    fn set_path(&mut self, escaped: &str) {
        if let Ok(path) = unescape(escaped, Part::Path) {
            self.raw_path = String::new();
            if escape(&path, Part::Path) != escaped {
                self.raw_path = escaped.into();
            }
            self.path = path;
        }
    }

    /// The address of a file.
    pub fn file(path: &str) -> Url {
        Url {
            scheme: "file".into(),
            path: path.into(),
            ..Url::default()
        }
    }

    pub fn is_abs(&self) -> bool {
        !self.scheme.is_empty()
    }

    pub fn host_text(&self) -> String {
        String::from_utf8_lossy(&self.host).into_owned()
    }

    pub fn escaped_path(&self) -> String {
        if !self.raw_path.is_empty()
            && valid_encoded(&self.raw_path, Part::Path)
            && unescape(&self.raw_path, Part::Path).is_ok_and(|path| path == self.path)
        {
            return self.raw_path.clone();
        }
        if self.path == b"*" {
            return "*".into();
        }
        escape(&self.path, Part::Path)
    }

    fn escaped_fragment(&self) -> String {
        if !self.raw_fragment.is_empty() && valid_encoded(&self.raw_fragment, Part::Fragment) {
            return self.raw_fragment.clone();
        }
        escape(&self.fragment, Part::Fragment)
    }

    /// Hides what the fragment held, whose own escapes would otherwise be written.
    pub fn set_fragment(&mut self, fragment: &str) {
        self.fragment = fragment.into();
        self.raw_fragment = String::new();
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut text = String::new();
        if !self.scheme.is_empty() {
            text = format!("{}:", self.scheme);
        }
        if self.opaque.is_empty() {
            let bare = self.host.is_empty() && self.user.is_none();
            let mut path = self.escaped_path();
            if !(bare && (self.scheme.is_empty() || self.omit_host)) {
                if !bare || !self.path.is_empty() {
                    text.push_str("//");
                }
                if let Some(user) = &self.user {
                    text.push_str(&escape(&user.username, Part::User));
                    if let Some(password) = &user.password {
                        text.push(':');
                        text.push_str(&escape(password, Part::User));
                    }
                    text.push('@');
                }
                text.push_str(&escape(&self.host, Part::Host));
            }
            if self.omit_host && bare && path.starts_with("//") {
                text.push_str("%2F");
                path.remove(0);
            }
            if !path.is_empty() && !path.starts_with('/') && !self.host.is_empty() {
                text.push('/');
            }
            if text.is_empty()
                && path
                    .split('/')
                    .next()
                    .is_some_and(|part| part.contains(':'))
            {
                text.push_str("./");
            }
            text.push_str(&path);
        } else {
            text.push_str(&self.opaque);
        }
        if self.force_query || !self.raw_query.is_empty() {
            text.push('?');
            text.push_str(&self.raw_query);
        }
        if !self.fragment.is_empty() {
            text.push('#');
            text.push_str(&self.escaped_fragment());
        }
        f.write_str(&text)
    }
}
