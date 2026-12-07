//! Strict parsing and normalization of network targets.
//!
//! Host names are compared exactly after normalization. Numeric forms that
//! resolvers interpret differently (`127.1`, `0x7f.0.0.1`, `2130706433`,
//! `0177.0.0.1`) are rejected instead of being guessed. IPv4-mapped IPv6
//! addresses (`::ffff:127.0.0.1`) are normalized to IPv4. Names are not
//! resolved here: DNS answers must be pinned by the enforcing layer.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A normalized host.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Host {
    Ip(IpAddr),
    Name(String),
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Host::Ip(IpAddr::V6(a)) => write!(f, "[{a}]"),
            Host::Ip(a) => write!(f, "{a}"),
            Host::Name(n) => f.write_str(n),
        }
    }
}

/// A host and port.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub host: Host,
    pub port: u16,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NetError {
    #[error("empty host")]
    Empty,
    #[error("invalid host {0:?}")]
    InvalidHost(String),
    #[error("ambiguous numeric host {0:?}")]
    AmbiguousNumeric(String),
    #[error("port must be 1..=65535")]
    InvalidPort,
    #[error("target must have the form host:port, got {0:?}")]
    Form(String),
}

/// Normalizes a host name or IP literal (IPv6 with or without brackets).
pub fn parse_host(raw: &str) -> Result<Host, NetError> {
    if raw.is_empty() {
        return Err(NetError::Empty);
    }
    let inner = raw.strip_prefix('[').and_then(|r| r.strip_suffix(']'));
    if let Some(v6) = inner {
        let a: Ipv6Addr = v6
            .parse()
            .map_err(|_| NetError::InvalidHost(raw.to_owned()))?;
        return Ok(Host::Ip(normalize_ip(IpAddr::V6(a))));
    }
    if raw.contains(':') {
        let a: Ipv6Addr = raw
            .parse()
            .map_err(|_| NetError::InvalidHost(raw.to_owned()))?;
        return Ok(Host::Ip(normalize_ip(IpAddr::V6(a))));
    }
    let name = raw.strip_suffix('.').unwrap_or(raw).to_ascii_lowercase();
    if name.is_empty() || name.len() > 253 {
        return Err(NetError::InvalidHost(raw.to_owned()));
    }
    // The std parser accepts only the strict dotted-quad form without leading zeros.
    if let Ok(a) = name.parse::<Ipv4Addr>() {
        return Ok(Host::Ip(IpAddr::V4(a)));
    }
    let labels: Vec<&str> = name.split('.').collect();
    for l in &labels {
        let ok = !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !ok {
            return Err(NetError::InvalidHost(raw.to_owned()));
        }
    }
    let last = labels.last().copied().unwrap_or("");
    // A name whose last label is numeric or hex-like is an alternative IPv4 form.
    if last.bytes().all(|b| b.is_ascii_digit()) || (last.starts_with("0x") && last.len() > 2) {
        return Err(NetError::AmbiguousNumeric(raw.to_owned()));
    }
    Ok(Host::Name(name))
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(a) => a.to_ipv4_mapped().map_or(IpAddr::V6(a), IpAddr::V4),
        v4 => v4,
    }
}

/// Parses `host:port` (`[v6]:port` for IPv6).
pub fn parse_target(raw: &str) -> Result<Target, NetError> {
    let (host, port) = if raw.starts_with('[') {
        let end = raw
            .find(']')
            .ok_or_else(|| NetError::Form(raw.to_owned()))?;
        let port = raw[end + 1..]
            .strip_prefix(':')
            .ok_or_else(|| NetError::Form(raw.to_owned()))?;
        (&raw[..=end], port)
    } else {
        let (h, p) = raw
            .rsplit_once(':')
            .ok_or_else(|| NetError::Form(raw.to_owned()))?;
        if h.contains(':') {
            return Err(NetError::Form(raw.to_owned()));
        }
        (h, p)
    };
    Ok(Target {
        host: parse_host(host)?,
        port: parse_port(port)?,
    })
}

/// Parses a decimal port without sign or leading zeros.
pub fn parse_port(raw: &str) -> Result<u16, NetError> {
    if raw.is_empty()
        || !raw.bytes().all(|b| b.is_ascii_digit())
        || (raw.len() > 1 && raw.starts_with('0'))
    {
        return Err(NetError::InvalidPort);
    }
    match raw.parse::<u16>() {
        Ok(0) | Err(_) => Err(NetError::InvalidPort),
        Ok(p) => Ok(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_rejects() {
        assert_eq!(
            parse_host("Example.COM.").map(|h| h.to_string()).as_deref(),
            Ok("example.com")
        );
        assert_eq!(
            parse_host("::ffff:127.0.0.1")
                .map(|h| h.to_string())
                .as_deref(),
            Ok("127.0.0.1")
        );
        assert_eq!(
            parse_host("[::1]").map(|h| h.to_string()).as_deref(),
            Ok("[::1]")
        );
        for bad in [
            "127.1",
            "0177.0.0.1",
            "2130706433",
            "0x7f.0.0.1",
            "a..b",
            "-a.com",
            "a_b.com",
            "ä.com",
            "user@host",
        ] {
            assert!(parse_host(bad).is_err(), "{bad}");
        }
        assert_eq!(
            parse_target("[::1]:8080").map(|t| t.to_string()).as_deref(),
            Ok("[::1]:8080")
        );
        for bad in [
            "host",
            "host:0",
            "host:080",
            "host:+80",
            "host:65536",
            "::1:80",
            "[::1]80",
        ] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }
}
