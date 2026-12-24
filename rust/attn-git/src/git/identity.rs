use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use crate::Result;
use crate::error::{Cause, Error};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Identity {
    pub host: String,
    pub owner: String,
    pub name: String,
}

impl std::fmt::Display for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.host, self.owner, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerName {
    pub owner: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoArg {
    Identity(Identity),
    Short(OwnerName),
}

fn valid_host(host: &str) -> bool {
    let end = |byte: Option<&u8>| {
        byte.is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    let bytes = host.as_bytes();
    end(bytes.first())
        && end(bytes.last())
        && bytes
            .iter()
            .all(|byte| end(Some(byte)) || matches!(byte, b'.' | b'-'))
}

fn valid_component(value: &str) -> bool {
    let allowed = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'.' | b'-')
    };
    !matches!(value, "" | "." | "..") && value.bytes().all(allowed)
}

fn without_user(authority: &str) -> &str {
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

pub fn parse_remote(remote: &str) -> Option<Identity> {
    let remote = remote.trim().trim_end_matches('/');
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    let (authority, path) = if let Some((scheme, rest)) = remote.split_once("://") {
        if attn_rt::golang::text::equal_fold(scheme, "file") {
            return None;
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = without_user(authority);
        (host.split(':').next().unwrap_or(host), path)
    } else {
        let (before, after) = remote.split_once(':')?;
        if before.contains('/') {
            return None;
        }
        (without_user(before), after)
    };
    let (owner, name) = path.trim_matches('/').split_once('/')?;
    let id = Identity {
        host: to_lower(authority),
        owner: to_lower(owner),
        name: to_lower(name),
    };
    let valid = valid_host(&id.host) && valid_component(&id.owner) && valid_component(&id.name);
    valid.then_some(id)
}

pub fn parse_identity(text: &str) -> Result<Identity> {
    let lower = to_lower(text.trim());
    let parts: Vec<&str> = lower.split('/').collect();
    match parts[..] {
        [host, owner, name]
            if valid_host(host) && valid_component(owner) && valid_component(name) =>
        {
            Ok(Identity {
                host: host.into(),
                owner: owner.into(),
                name: name.into(),
            })
        }
        _ => Err(Error::new(
            "repository identity must be host/owner/repository",
        )),
    }
}

pub fn parse_repo_arg(text: &str) -> Result<RepoArg> {
    let text = text.trim();
    let quoted = quote(text);
    let refused = || {
        Error::new(format!(
            "{quoted} is not a repository; pass host/owner/name or owner/name"
        ))
    };
    if text.contains(':') || text.contains('@') {
        return Err(match parse_remote(text) {
            Some(id) => Error::new(format!(
                "{quoted} is a clone URL; pass the repository as {id}"
            )),
            None => refused(),
        });
    }
    let lower = to_lower(text);
    let parts: Vec<&str> = lower.split('/').collect();
    match parts[..] {
        [_, _, _] => parse_identity(text)
            .map(RepoArg::Identity)
            .map_err(|_| refused()),
        [owner, name] if valid_component(owner) && valid_component(name) => {
            Ok(RepoArg::Short(OwnerName {
                owner: owner.into(),
                name: name.into(),
            }))
        }
        [name] if valid_component(name) => Err(Error::caused(
            format!(
                "{} is only a name; pass owner/{name} or host/owner/{name}",
                quote(name)
            ),
            Cause::BareName(name.into()),
        )),
        _ => Err(refused()),
    }
}
