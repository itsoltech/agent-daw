//! Build versions, saved versions and Agent DAW release tags.

use std::cmp::Ordering;
use std::fmt;

const TAG_PREFIX: &str = "agent-daw-v";

fn valid_identifier(id: &str) -> bool {
	!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn numeric(id: &str) -> bool {
	!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn leading_zero(id: &str) -> bool {
	id.len() > 1 && id.starts_with('0')
}

/// `major.minor.patch[-pre]`; build metadata (`+...`) is ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
	pub major: u64,
	pub minor: u64,
	pub patch: u64,
	/// Pre-release identifiers (`rc.1` → `["rc", "1"]`), empty for a release.
	pub pre: Vec<String>,
}

impl Version {
	/// Local versions can also be spelled `v1.2.3` or `1.2` (patch 0).
	pub fn parse(text: &str) -> Option<Self> {
		if text.starts_with(TAG_PREFIX) {
			return Self::from_release_tag(text);
		}
		let text = text
			.strip_prefix('v')
			.or_else(|| text.strip_prefix('V'))
			.unwrap_or(text);
		let text = match text.split_once('+') {
			Some((version, build)) if build.split('.').all(valid_identifier) => version,
			Some(_) => return None,
			None => text,
		};
		Self::parse_version(text, false)
	}

	/// Remote tags require the product prefix and a full version without build metadata.
	pub(crate) fn from_release_tag(tag: &str) -> Option<Self> {
		let version = tag.strip_prefix(TAG_PREFIX)?;
		if tag.len() > 128 {
			return None;
		}
		Self::parse_version(version, true)
	}

	fn parse_version(text: &str, release_tag: bool) -> Option<Self> {
		let (core, pre) = match text.split_once('-') {
			Some((c, p)) => (c, Some(p)),
			None => (text, None),
		};
		let mut parts = core.split('.');
		let mut number = |required: bool| -> Option<u64> {
			match parts.next() {
				Some(p) if numeric(p) && !leading_zero(p) => p.parse().ok(),
				None if !required => Some(0),
				_ => None,
			}
		};
		let (major, minor, patch) = (number(true)?, number(true)?, number(release_tag)?);
		if parts.next().is_some() {
			return None;
		}
		let pre = match pre {
			Some(p) => {
				if release_tag && p.split(['.', '-']).any(str::is_empty) {
					return None;
				}
				let mut ids = Vec::new();
				for id in p.split('.') {
					if !valid_identifier(id) || (numeric(id) && leading_zero(id)) {
						return None;
					}
					ids.push(id.to_owned());
				}
				ids
			}
			None => Vec::new(),
		};
		Some(Self {
			major,
			minor,
			patch,
			pre,
		})
	}

	pub fn is_prerelease(&self) -> bool {
		!self.pre.is_empty()
	}
}

impl Ord for Version {
	fn cmp(&self, other: &Self) -> Ordering {
		(self.major, self.minor, self.patch)
			.cmp(&(other.major, other.minor, other.patch))
			.then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
				(true, true) => Ordering::Equal,
				// A release sorts after its own pre-releases.
				(true, false) => Ordering::Greater,
				(false, true) => Ordering::Less,
				(false, false) => {
					for (a, b) in self.pre.iter().zip(&other.pre) {
						let o = match (numeric(a), numeric(b)) {
							// Numeric identifiers have no leading zeros and can exceed u64.
							(true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
							(true, false) => Ordering::Less,
							(false, true) => Ordering::Greater,
							(false, false) => a.cmp(b),
						};
						if o != Ordering::Equal {
							return o;
						}
					}
					self.pre.len().cmp(&other.pre.len())
				}
			})
	}
}

impl PartialOrd for Version {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

impl fmt::Display for Version {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
		if !self.pre.is_empty() {
			write!(f, "-{}", self.pre.join("."))?;
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn v(s: &str) -> Version {
		Version::parse(s).unwrap()
	}

	#[test]
	fn parses_tags() {
		assert_eq!(v("agent-daw-v0.2.0"), v("0.2.0"));
		assert_eq!(v("v0.3.2"), v("0.3.2"));
		assert_eq!(v("1.2").patch, 0);
		assert_eq!(v("1.2.3+build.5"), v("1.2.3"));
		assert_eq!(v("0.4.0-rc.1").pre, ["rc", "1"]);
		assert_eq!(v("v0.4.0-rc.1").to_string(), "0.4.0-rc.1");
		for bad in [
			"",
			"v",
			"1",
			"1.x.3",
			"1.2.3.4",
			"1.2.3-",
			"1.2.3-a..b",
			"01.2.3",
			"1.2.3-rc.01",
			"1.2.3-rc/1",
			"1.2.3+",
			"1.2.3+build+suffix",
			"1.2.3+../file",
			"agent-daw-v1.2",
			"agent-daw-v1.2.3+build.5",
			"agent-daw-v1.2.3--dev",
			"latest",
		] {
			assert!(Version::parse(bad).is_none(), "{bad}");
		}
	}

	#[test]
	fn orders_like_semver() {
		let sorted = [
			"0.3.2",
			"0.3.10",
			"0.4.0-alpha",
			"0.4.0-alpha.1",
			"0.4.0-alpha.beta",
			"0.4.0-beta.2",
			"0.4.0-beta.11",
			"0.4.0-beta.18446744073709551616",
			"0.4.0-beta.a",
			"0.4.0-rc.1",
			"0.4.0",
			"1.0.0",
		];
		for w in sorted.windows(2) {
			assert!(v(w[0]) < v(w[1]), "{} < {}", w[0], w[1]);
		}
		assert!(v("0.4.0-rc.1").is_prerelease() && !v("0.4.0").is_prerelease());
	}
}
