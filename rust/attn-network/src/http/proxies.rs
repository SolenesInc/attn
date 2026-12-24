use std::net::IpAddr;

use reqwest::Url;

/// The proxies that the environment names, by Go's rules: `ALL_PROXY` is not read, and what is on this machine is asked
/// directly.
#[derive(Clone, Debug, Default)]
pub struct Proxies {
    http: Option<Url>,
    https: Option<Url>,
    direct: Vec<Direct>,
}

/// What `NO_PROXY` leaves out.
#[derive(Clone, Debug)]
enum Direct {
    Everything,
    Network(IpAddr, u32),
    Address(IpAddr, Option<u16>),
    /// Begins with a dot. The bare domain counts too, unless the entry began with one.
    Domain {
        suffix: String,
        bare: bool,
        port: Option<u16>,
    },
}

/// What stands before an IPv4 address that is written as an IPv6 one.
const MAPPED_BITS: u32 = 96;

impl Proxies {
    /// The names in capitals come first, as in the copy of httpproxy that Go's net/http has. The module of that name reads
    /// the others first.
    pub fn of_environment() -> Proxies {
        let first = |names: [&str; 2]| {
            let mut set = names.iter().filter_map(|name| std::env::var(name).ok());
            set.find(|value| !value.is_empty()).unwrap_or_default()
        };
        Proxies::new(
            &first(["HTTP_PROXY", "http_proxy"]),
            &first(["HTTPS_PROXY", "https_proxy"]),
            &first(["NO_PROXY", "no_proxy"]),
        )
    }

    pub fn new(http: &str, https: &str, no_proxy: &str) -> Proxies {
        let entries = no_proxy.split(',').map(|entry| entry.trim().to_lowercase());
        Proxies {
            http: address_of(http),
            https: address_of(https),
            direct: entries.filter_map(|entry| Direct::parse(&entry)).collect(),
        }
    }

    /// The proxy that a request to `url` goes through, or nothing when it goes directly.
    pub fn proxy_of(&self, url: &Url) -> Option<&Url> {
        let proxy = match url.scheme() {
            "http" => self.http.as_ref(),
            "https" => self.https.as_ref(),
            _ => None,
        }?;
        let host = url.host_str()?.trim_matches(['[', ']']);
        let address = host.parse::<IpAddr>().ok().map(|ip| ip.to_canonical());
        if host == "localhost" || address.is_some_and(|ip| ip.is_loopback()) {
            return None;
        }
        let port = url.port_or_known_default();
        let mut direct = self.direct.iter();
        (!direct.any(|direct| direct.holds(host, address, port))).then_some(proxy)
    }
}

fn address_of(proxy: &str) -> Option<Url> {
    if proxy.is_empty() {
        return None;
    }
    let whole = Url::parse(proxy).ok().filter(Url::has_host);
    whole.or_else(|| Url::parse(&format!("http://{proxy}")).ok())
}

impl Direct {
    fn parse(entry: &str) -> Option<Direct> {
        if entry == "*" {
            return Some(Direct::Everything);
        }
        if let Some((network, bits)) = entry.split_once('/')
            && let (Ok(network), Ok(bits)) = (network.parse::<IpAddr>(), bits.parse())
            && bits <= width(network)
        {
            return Some(match network.to_canonical() {
                IpAddr::V4(mapped) if network.is_ipv6() && bits >= MAPPED_BITS => {
                    Direct::Network(mapped.into(), bits - MAPPED_BITS)
                }
                _ => Direct::Network(network, bits),
            });
        }
        let (host, port) = match entry.rsplit_once(':') {
            Some((host, port)) if host.starts_with('[') && host.ends_with(']') => {
                (&host[1..host.len() - 1], Some(port))
            }
            Some((host, port)) if !host.contains(':') => (host, Some(port)),
            _ => (entry, None),
        };
        if host.is_empty() {
            return None;
        }
        let port = match port {
            None | Some("") => None,
            Some(port) => Some(port.parse().ok()?),
        };
        if let Ok(address) = host.parse::<IpAddr>() {
            return Some(Direct::Address(address.to_canonical(), port));
        }
        let host = host
            .strip_prefix('*')
            .filter(|rest| rest.starts_with('.'))
            .unwrap_or(host);
        let bare = !host.starts_with('.');
        Some(Direct::Domain {
            suffix: if bare {
                format!(".{host}")
            } else {
                host.into()
            },
            bare,
            port,
        })
    }

    fn holds(&self, host: &str, address: Option<IpAddr>, at: Option<u16>) -> bool {
        match self {
            Direct::Everything => true,
            Direct::Network(network, bits) => address.is_some_and(|address| {
                width(address) == width(*network)
                    && (number(address) ^ number(*network))
                        .checked_shr(width(address) - bits)
                        .unwrap_or(0)
                        == 0
            }),
            Direct::Address(named, port) => {
                address == Some(*named) && (port.is_none() || *port == at)
            }
            Direct::Domain { suffix, bare, port } => {
                address.is_none()
                    && (host.ends_with(suffix.as_str()) || *bare && host == &suffix[1..])
                    && (port.is_none() || *port == at)
            }
        }
    }
}

fn width(address: IpAddr) -> u32 {
    if address.is_ipv4() { 32 } else { 128 }
}

fn number(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(address) => address.to_bits().into(),
        IpAddr::V6(address) => address.to_bits(),
    }
}
