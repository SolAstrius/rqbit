//! Per-host proxy routing for the session's HTTP client (HTTP(S) trackers,
//! torrent URL fetches, block/allow lists).
//!
//! Each rule is `PATTERN=TARGET`:
//!
//! - `PATTERN` is a host: `*` (every host), `*.example.org` (example.org and
//!   any subdomain of it) or an exact host name / IP literal. Case-insensitive.
//! - `TARGET` is a proxy URL (`socks5://`, `socks5h://`, `http://`, `https://`)
//!   or `direct` for no proxy at all.
//!
//! The first matching rule wins. A request that matches no rule falls back to
//! the session's `proxy_url`, or goes direct if there is none.
//!
//! Peer connections, DHT and UDP trackers are not affected.

use std::{fmt, str::FromStr};

use anyhow::{Context, bail};
use url::Url;

#[derive(Clone, PartialEq, Eq)]
pub struct HttpProxyRule {
    pattern: HostPattern,
    /// `None` = connect directly.
    target: Option<Url>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HostPattern {
    Any,
    /// Lowercased, no leading dot. Matches the domain itself and subdomains.
    Domain(String),
    /// Lowercased.
    Exact(String),
}

impl HostPattern {
    fn matches(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.');
        match self {
            HostPattern::Any => true,
            HostPattern::Exact(h) => host.eq_ignore_ascii_case(h),
            HostPattern::Domain(d) => {
                if host.eq_ignore_ascii_case(d) {
                    return true;
                }
                host.len() > d.len()
                    && host.as_bytes()[host.len() - d.len() - 1] == b'.'
                    && host[host.len() - d.len()..].eq_ignore_ascii_case(d)
            }
        }
    }
}

impl fmt::Display for HostPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostPattern::Any => f.write_str("*"),
            HostPattern::Domain(d) => write!(f, "*.{d}"),
            HostPattern::Exact(h) => f.write_str(h),
        }
    }
}

impl HttpProxyRule {
    pub fn matches(&self, host: &str) -> bool {
        self.pattern.matches(host)
    }

    pub fn target(&self) -> Option<&Url> {
        self.target.as_ref()
    }
}

impl FromStr for HttpProxyRule {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> anyhow::Result<Self> {
        let (pattern, target) = s
            .split_once('=')
            .with_context(|| format!("proxy rule {s:?}: expected PATTERN=TARGET"))?;
        let pattern = pattern.trim().to_ascii_lowercase();
        let pattern = match pattern.as_str() {
            "" => bail!("proxy rule {s:?}: empty host pattern"),
            "*" => HostPattern::Any,
            p => match p.strip_prefix("*.").map(|d| d.trim_end_matches('.')) {
                Some(d) if !d.is_empty() && !d.contains('*') => HostPattern::Domain(d.to_owned()),
                Some(_) => bail!("proxy rule {s:?}: bad host pattern"),
                None if p.contains('*') => {
                    bail!("proxy rule {s:?}: '*' is only allowed as a leading '*.' label")
                }
                None => match p.trim_end_matches('.') {
                    "" => bail!("proxy rule {s:?}: empty host pattern"),
                    h => HostPattern::Exact(h.to_owned()),
                },
            },
        };
        let target = target.trim();
        let target = if target.eq_ignore_ascii_case("direct") {
            None
        } else {
            let url =
                Url::parse(target).with_context(|| format!("proxy rule {s:?}: bad proxy url"))?;
            match url.scheme() {
                "socks5" | "socks5h" | "http" | "https" => {}
                other => bail!("proxy rule {s:?}: unsupported proxy scheme {other:?}"),
            }
            Some(url)
        };
        Ok(Self { pattern, target })
    }
}

// Hides proxy credentials so rules can be logged.
impl fmt::Debug for HttpProxyRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for HttpProxyRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.target {
            None => write!(f, "{}=direct", self.pattern),
            Some(u) => {
                let mut u = u.clone();
                if !u.username().is_empty() || u.password().is_some() {
                    let _ = u.set_username("***");
                    let _ = u.set_password(None);
                }
                write!(f, "{}={}", self.pattern, u)
            }
        }
    }
}

/// What a request to `url` should use: `Some(proxy)` or `None` for direct.
pub(crate) fn route(rules: &[HttpProxyRule], default: Option<&Url>, url: &Url) -> Option<Url> {
    let Some(host) = url.host_str() else {
        return default.cloned();
    };
    // Url::host_str() keeps the brackets of IPv6 literals.
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match rules.iter().find(|r| r.matches(host)) {
        Some(rule) => rule.target.clone(),
        None => default.cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(s: &str) -> HttpProxyRule {
        s.parse().unwrap()
    }

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn domain_pattern_matches_apex_and_subdomains_only() {
        let r = rule("*.t-ru.org=socks5h://10.0.0.11:1080");
        assert!(r.matches("t-ru.org"));
        assert!(r.matches("bt3.t-ru.org"));
        assert!(r.matches("BT.T-RU.ORG."));
        assert!(!r.matches("evilt-ru.org"));
        assert!(!r.matches("t-ru.org.evil.com"));
    }

    #[test]
    fn exact_and_any() {
        assert!(rule("tracker.example=direct").matches("Tracker.Example"));
        assert!(!rule("tracker.example=direct").matches("a.tracker.example"));
        assert!(rule("*=direct").matches("anything"));
    }

    #[test]
    fn first_match_wins_then_default() {
        let rules = vec![
            rule("*.t-ru.org=socks5h://10.0.0.11:1080"),
            rule("retracker.local=direct"),
        ];
        let default = u("socks5://warp-socks:1080");
        assert_eq!(
            route(&rules, Some(&default), &u("http://bt4.t-ru.org/ann?pk=x")),
            Some(u("socks5h://10.0.0.11:1080"))
        );
        assert_eq!(
            route(
                &rules,
                Some(&default),
                &u("http://retracker.local/announce")
            ),
            None
        );
        assert_eq!(
            route(
                &rules,
                Some(&default),
                &u("http://nyaa.tracker.wf:7777/announce")
            ),
            Some(default.clone())
        );
        assert_eq!(route(&rules, None, &u("http://other/")), None);
    }

    #[test]
    fn ipv6_literal_host() {
        let rules = vec![rule("::1=direct")];
        let default = u("socks5://p:1080");
        assert_eq!(route(&rules, Some(&default), &u("http://[::1]:80/")), None);
    }

    #[test]
    fn rejects_bad_rules() {
        for bad in [
            "noequals",
            "=direct",
            "a*b=direct",
            "*.=direct",
            "x=ftp://h",
            "x=not a url",
        ] {
            assert!(bad.parse::<HttpProxyRule>().is_err(), "{bad}");
        }
    }

    #[test]
    fn display_hides_credentials() {
        let r = rule("*=socks5://user:secret@h:1080");
        let s = r.to_string();
        assert!(!s.contains("secret") && !s.contains("user"), "{s}");
    }
}
