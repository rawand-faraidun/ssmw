//! Which SQL Servers SSMW may connect to (`SSMW_ALLOWED_TARGETS`) — the SSRF guard.
//!
//! Entries (comma separated): `*` (any public or private address), a host name (`sql01.corp.example`), a
//! wildcard suffix (`*.corp.example`), an IP address, or a CIDR range (`10.20.0.0/16`, `fd00::/8`).
//! Link-local and cloud metadata addresses (`169.254.0.0/16`, `fe80::/10`, `fd00:ec2::254`, `100.100.100.200`) are refused
//! unless an IP/CIDR entry names them explicitly.

use std::net::IpAddr;

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rule {
	Any,
	Host(String),
	Suffix(String),
	Net { addr: IpAddr, prefix: u8 },
}

/// Parsed allowlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetPolicy {
	rules: Vec<Rule>,
}

impl Default for TargetPolicy {
	/// Allow everything except link-local / metadata addresses.
	fn default() -> Self {
		Self { rules: vec![Rule::Any] }
	}
}

impl TargetPolicy {
	/// Parses `SSMW_ALLOWED_TARGETS`.
	pub fn parse(text: &str) -> Result<Self> {
		let mut rules = Vec::new();
		for entry in text.split(',').map(str::trim).filter(|e| !e.is_empty()) {
			rules.push(
				parse_rule(entry).ok_or_else(|| Error::Invalid(format!("invalid SSMW_ALLOWED_TARGETS entry `{entry}`")))?,
			);
		}
		if rules.is_empty() {
			return Err(Error::Invalid("SSMW_ALLOWED_TARGETS is empty".into()));
		}
		Ok(Self { rules })
	}

	/// Checks a host as typed by the user plus every address it resolved to. All addresses must pass.
	pub fn check(&self, host: &str, resolved: &[IpAddr]) -> Result<()> {
		if resolved.is_empty() {
			return Err(Error::Connection(format!("cannot resolve `{host}`")));
		}
		let host = host.trim_end_matches('.').to_ascii_lowercase();
		let host_ok = self.rules.iter().any(|r| match r {
			Rule::Any => true,
			Rule::Host(h) => *h == host,
			Rule::Suffix(s) => host.ends_with(s.as_str()) && host.len() > s.len(),
			Rule::Net { .. } => false,
		});
		for ip in resolved {
			let explicitly = self
				.rules
				.iter()
				.any(|r| matches!(r, Rule::Net { addr, prefix } if in_net(*ip, *addr, *prefix)));
			if is_sensitive(*ip) && !explicitly {
				return Err(Error::TargetNotAllowed(format!(
					"`{host}` resolves to {ip}, a link-local or metadata address; allow it explicitly in SSMW_ALLOWED_TARGETS"
				)));
			}
			if !host_ok && !explicitly {
				return Err(Error::TargetNotAllowed(format!(
					"`{host}` ({ip}) is not in SSMW_ALLOWED_TARGETS"
				)));
			}
		}
		Ok(())
	}
}

fn parse_rule(entry: &str) -> Option<Rule> {
	if entry == "*" {
		return Some(Rule::Any);
	}
	if let Some((ip, prefix)) = entry.split_once('/') {
		let addr: IpAddr = ip.parse().ok()?;
		let prefix: u8 = prefix.parse().ok()?;
		let max = if addr.is_ipv4() { 32 } else { 128 };
		return (prefix <= max).then_some(Rule::Net { addr, prefix });
	}
	if let Ok(addr) = entry.trim_matches(['[', ']']).parse::<IpAddr>() {
		let prefix = if addr.is_ipv4() { 32 } else { 128 };
		return Some(Rule::Net { addr, prefix });
	}
	let lower = entry.to_ascii_lowercase();
	let valid = |s: &str| {
		!s.is_empty()
			&& s
				.chars()
				.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
	};
	if let Some(suffix) = lower.strip_prefix("*.") {
		return valid(suffix).then(|| Rule::Suffix(format!(".{suffix}")));
	}
	valid(&lower).then_some(Rule::Host(lower))
}

/// An IP network (`10.0.0.0/8`, `fd00::/8`) or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
	addr: IpAddr,
	prefix: u8,
}

impl Cidr {
	pub fn parse(text: &str) -> Option<Self> {
		match parse_rule(text.trim())? {
			Rule::Net { addr, prefix } => Some(Self { addr, prefix }),
			_ => None,
		}
	}

	/// Parses a comma-separated list (e.g. `SSMW_TRUSTED_PROXIES`).
	pub fn parse_list(text: &str) -> Result<Vec<Self>> {
		text
			.split(',')
			.map(str::trim)
			.filter(|e| !e.is_empty())
			.map(|e| Self::parse(e).ok_or_else(|| Error::Invalid(format!("invalid address or network `{e}`"))))
			.collect()
	}

	/// How many leading bits name the network (32 / 128: one address).
	pub const fn prefix(&self) -> u8 {
		self.prefix
	}

	pub const fn is_ipv4(&self) -> bool {
		self.addr.is_ipv4()
	}

	pub fn contains(&self, ip: IpAddr) -> bool {
		in_net(ip, self.addr, self.prefix)
	}
}

fn in_net(ip: IpAddr, net: IpAddr, prefix: u8) -> bool {
	match (ip, net) {
		(IpAddr::V4(a), IpAddr::V4(b)) => {
			let mask = if prefix == 0 {
				0
			} else {
				u32::MAX << (32 - u32::from(prefix))
			};
			u32::from(a) & mask == u32::from(b) & mask
		}
		(IpAddr::V6(a), IpAddr::V6(b)) => {
			let mask = if prefix == 0 {
				0
			} else {
				u128::MAX << (128 - u32::from(prefix))
			};
			u128::from(a) & mask == u128::from(b) & mask
		}
		_ => false,
	}
}

fn is_sensitive(ip: IpAddr) -> bool {
	match ip {
		IpAddr::V4(v4) => v4.is_link_local() || v4.octets() == [100, 100, 100, 200],
		IpAddr::V6(v6) => {
			let seg = v6.segments();
			(seg[0] & 0xffc0) == 0xfe80
				|| v6 == "fd00:ec2::254".parse::<std::net::Ipv6Addr>().unwrap_or(v6)
				|| v6.to_ipv4_mapped().is_some_and(|v4| is_sensitive(IpAddr::V4(v4)))
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ip(s: &str) -> IpAddr {
		s.parse().expect("ip")
	}

	#[test]
	fn default_allows_normal_hosts_but_not_metadata() {
		let p = TargetPolicy::default();
		assert!(p.check("sql01", &[ip("10.0.0.5")]).is_ok());
		assert!(p.check("db.example.com", &[ip("203.0.113.7")]).is_ok());
		assert!(matches!(
			p.check("evil", &[ip("169.254.169.254")]),
			Err(Error::TargetNotAllowed(_))
		));
		assert!(p.check("evil6", &[ip("fe80::1")]).is_err());
		assert!(p.check("mapped", &[ip("::ffff:169.254.169.254")]).is_err());
		assert!(p.check("nothing", &[]).is_err());
	}

	#[test]
	fn hosts_suffixes_and_networks() {
		let p = TargetPolicy::parse("sql01.corp.example, *.db.example, 10.20.0.0/16, 192.0.2.10").expect("parse");
		assert!(p.check("SQL01.corp.example", &[ip("198.51.100.1")]).is_ok());
		assert!(p.check("a.db.example", &[ip("198.51.100.2")]).is_ok());
		assert!(
			p.check("db.example", &[ip("198.51.100.2")]).is_err(),
			"suffix needs a label in front"
		);
		assert!(p.check("anything", &[ip("10.20.3.4")]).is_ok());
		assert!(p.check("other", &[ip("10.21.0.1")]).is_err());
		assert!(p.check("pinned", &[ip("192.0.2.10")]).is_ok());
		// Every resolved address must pass.
		assert!(p.check("anything", &[ip("10.20.3.4"), ip("10.99.0.1")]).is_err());
	}

	#[test]
	fn metadata_only_when_named_explicitly() {
		assert!(
			TargetPolicy::parse("*")
				.expect("p")
				.check("x", &[ip("169.254.1.1")])
				.is_err()
		);
		assert!(
			TargetPolicy::parse("169.254.0.0/16")
				.expect("p")
				.check("x", &[ip("169.254.1.1")])
				.is_ok()
		);
	}

	#[test]
	fn cidr_lists() {
		let list = Cidr::parse_list("10.0.0.0/8, 192.0.2.1 ,fd00::/8").expect("parse");
		assert!(list[0].contains(ip("10.9.9.9")));
		assert!(list[1].contains(ip("192.0.2.1")) && !list[1].contains(ip("192.0.2.2")));
		assert!(list[2].contains(ip("fd12::1")));
		assert!(Cidr::parse_list("sql01").is_err());
	}

	#[test]
	fn rejects_bad_entries() {
		assert!(TargetPolicy::parse("").is_err());
		assert!(TargetPolicy::parse("10.0.0.0/33").is_err());
		assert!(TargetPolicy::parse("bad host!").is_err());
		assert!(TargetPolicy::parse("*.").is_err());
	}
}
