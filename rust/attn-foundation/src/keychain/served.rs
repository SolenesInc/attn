//! The keychain that a test serves over HTTP, on its own machine.
#![expect(
    clippy::disallowed_types,
    reason = "test HTTP keychain client uses blocking TcpStream on a test thread"
)]

use std::io::{Read, Write};
use std::net::TcpStream;

use super::Fault;

/// HTTP/1.0, so the answer is not chunked and ends where the connection does. The request goes out in one write: a server
/// that refuses it without reading the body closes, and a body that arrives after that resets the connection.
fn exchange(url: &str, method: &str, target: &str, body: &str) -> Result<(u16, String), String> {
    let host = url.strip_prefix("http://").unwrap_or(url);
    let failed = |err: std::io::Error| format!("{method} {url}{target}: {err}");
    let mut conn = TcpStream::connect(host).map_err(failed)?;
    let length = body.len();
    let request = format!(
        "{method} {target} HTTP/1.0\r\nHost: {host}\r\nContent-Length: {length}\r\n\r\n{body}"
    );
    conn.write_all(request.as_bytes()).map_err(failed)?;
    let mut answer = String::new();
    conn.read_to_string(&mut answer).map_err(failed)?;
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let status = head.split(' ').nth(1).and_then(|code| code.parse().ok());
    let status =
        status.ok_or_else(|| format!("{method} {url}{target}: malformed HTTP response"))?;
    Ok((status, body.into()))
}

pub fn present(url: &str) -> bool {
    exchange(url, "GET", "/", "").is_ok_and(|(status, _)| status == 200)
}

fn escaped(text: &str) -> String {
    let escape = |b: u8| match b {
        b if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) => char::from(b).to_string(),
        b' ' => "+".into(),
        b => format!("%{b:02X}"),
    };
    text.bytes().map(escape).collect()
}

pub fn call(
    url: &str,
    method: &str,
    service: &str,
    user: &str,
    body: &str,
) -> Result<String, Fault> {
    let target = format!("/item?service={}&user={}", escaped(service), escaped(user));
    match exchange(url, method, &target, body)? {
        (200, answer) => Ok(answer),
        (404, _) => Err(Fault::NotFound),
        (_, why) => Err(Fault::Refused(why)),
    }
}
