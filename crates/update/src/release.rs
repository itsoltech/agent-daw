//! The latest GitHub release and whether it is newer than this build.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{CURRENT_VERSION, Fetcher, LATEST_URL, RELEASES_URL, UpdateError, Version};

/// Split the original URL before any URL parser could normalize away path traversal.
/// The caller checks the tag against the release or parses it as a product tag.
pub(crate) fn asset_parts(url: &str) -> Option<(&str, &str)> {
	let (tag, name) = url
		.strip_prefix(RELEASES_URL)?
		.strip_prefix("/download/")?
		.split_once('/')?;
	if name.len() > 255
		|| !name.starts_with(|c: char| c.is_ascii_alphanumeric())
		|| name.ends_with('.')
		|| name.contains("..")
		|| !name
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
	{
		return None;
	}
	Some((tag, name))
}

/// One downloadable file of a release.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
	pub name: String,
	#[serde(rename = "browser_download_url")]
	pub url: String,
	#[serde(default)]
	pub size: u64,
}

/// What the app needs of a GitHub release (field names as the REST API sends them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
	#[serde(rename = "tag_name")]
	pub tag: String,
	#[serde(default)]
	pub name: Option<String>,
	/// Release notes (Markdown).
	#[serde(default)]
	pub body: Option<String>,
	pub html_url: String,
	pub draft: bool,
	pub prerelease: bool,
	#[serde(default)]
	pub assets: Vec<Asset>,
}

impl Release {
	pub fn parse(json: &str) -> Result<Self, UpdateError> {
		let r: Self = serde_json::from_str(json).map_err(|e| UpdateError::Parse(e.to_string()))?;
		r.validate_metadata()?;
		Ok(r)
	}

	fn validate_metadata(&self) -> Result<(), UpdateError> {
		if self.version().is_none() {
			return Err(UpdateError::Parse("invalid Agent DAW release tag".into()));
		}
		if self.html_url != format!("{RELEASES_URL}/tag/{}", self.tag) {
			return Err(UpdateError::Parse("unexpected release page URL".into()));
		}
		let mut names = HashSet::new();
		for asset in &self.assets {
			if asset_parts(&asset.url) != Some((&self.tag, &asset.name)) {
				return Err(UpdateError::Parse(
					"unexpected release asset name or URL".into(),
				));
			}
			// Treat filenames that collide on a case-insensitive filesystem as duplicates.
			if !names.insert(asset.name.to_ascii_lowercase()) {
				return Err(UpdateError::Parse("duplicate release asset name".into()));
			}
		}
		Ok(())
	}

	/// Recheck public metadata and the upgrade policy before installation. The
	/// installer separately requires the platform package, checksums and signature.
	pub fn validate(&self) -> Result<(), UpdateError> {
		self.validate_metadata()?;
		if !self.is_newer_than(CURRENT_VERSION) {
			return Err(UpdateError::Install(
				"only a newer stable Agent DAW release can be installed".into(),
			));
		}
		Ok(())
	}

	pub fn version(&self) -> Option<Version> {
		Version::from_release_tag(&self.tag)
	}

	/// True for a published, final release newer than `current` (drafts and pre-releases
	/// are never offered).
	pub fn is_newer_than(&self, current: &str) -> bool {
		if self.draft || self.prerelease {
			return false;
		}
		match (self.version(), Version::parse(current)) {
			(Some(latest), Some(current)) => !latest.is_prerelease() && latest > current,
			_ => false,
		}
	}

	pub fn asset(&self, name: &str) -> Option<&Asset> {
		self.assets.iter().find(|a| a.name == name)
	}

	/// The release notes cut to about `max_chars` (at a line end when possible), and
	/// whether they were cut.
	pub fn notes_excerpt(&self, max_chars: usize) -> (String, bool) {
		let body = self.body.as_deref().unwrap_or("").trim();
		if body.chars().count() <= max_chars {
			return (body.to_string(), false);
		}
		let cut: String = body.chars().take(max_chars).collect();
		let cut = match cut.rfind('\n') {
			Some(i) if i > max_chars / 2 => cut[..i].to_string(),
			_ => cut,
		};
		(format!("{}…", cut.trim_end()), true)
	}
}

/// Asks GitHub for the latest release (whatever its version; see
/// [`Release::is_newer_than`]).
pub fn check(fetcher: &dyn Fetcher) -> Result<Release, UpdateError> {
	Release::parse(&fetcher.text(LATEST_URL)?)
}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;
	use serde_json::{Value, json};

	pub(crate) fn release_json(tag: &str, prerelease: bool) -> String {
		let v = tag
			.strip_prefix("agent-daw-v")
			.or_else(|| tag.strip_prefix('v'))
			.unwrap_or(tag);
		let tag = format!("agent-daw-v{v}");
		let assets = [
			format!("agent-daw-{v}-linux-x86_64.tar.gz"),
			format!("agent-daw-{v}-linux-x86_64.AppImage"),
			format!("agent-daw-{v}-windows-x86_64.zip"),
			format!("agent-daw-{v}-windows-x86_64-setup.exe"),
			format!("agent-daw-{v}-macos-universal.dmg"),
			format!("agent-daw-{v}-source.tar.gz"),
			"SHA256SUMS".into(),
			"SHA256SUMS.sig".into(),
			"install.sh".into(),
			"install.ps1".into(),
		]
		.map(|name| {
			json!({
				"name": name,
				"browser_download_url": format!("{RELEASES_URL}/download/{tag}/{name}"),
				"size": 10
			})
		});
		json!({
			"tag_name": tag,
			"name": format!("Agent DAW {v}"),
			"body": "## Added\n- things",
			"html_url": format!("{RELEASES_URL}/tag/{tag}"),
			"draft": false,
			"prerelease": prerelease,
			"assets": assets
		})
		.to_string()
	}

	#[test]
	fn parses_the_api_answer_and_compares() {
		let r = Release::parse(&release_json("agent-daw-v0.4.0", false)).unwrap();
		assert_eq!(r.version(), Version::parse("0.4.0"));
		assert_eq!(r.assets.len(), 10);
		assert!(r.asset("SHA256SUMS").is_some());
		assert!(r.asset("SHA256SUMS.sig").is_some());
		assert!(r.is_newer_than("0.3.2"));
		assert!(!r.is_newer_than("0.4.0"));
		assert!(!r.is_newer_than("0.5.0-rc.1"));
		assert!(!r.is_newer_than("unknown"));
		assert!(Release::parse(r#"{"tag_name":"nightly"}"#).is_err());
		assert!(Release::parse("<html>").is_err());
	}

	#[test]
	fn only_newer_published_stable_versions_can_be_installed() {
		let mut draft = Release::parse(&release_json("v999.0.0", false)).unwrap();
		assert!(draft.validate().is_ok());
		draft.draft = true;
		for r in [
			draft,
			Release::parse(&release_json("v999.0.0", true)).unwrap(),
			Release::parse(&release_json("v999.0.0-rc.1", false)).unwrap(),
			Release::parse(&release_json(CURRENT_VERSION, false)).unwrap(),
			Release::parse(&release_json("v0.0.1", false)).unwrap(),
		] {
			assert!(!r.is_newer_than(CURRENT_VERSION));
			assert!(r.validate().is_err());
		}
	}

	#[test]
	fn partial_releases_can_be_displayed_but_publication_status_is_required() {
		let mut data: Value = serde_json::from_str(&release_json("v999.0.0", false)).unwrap();
		data["assets"] = json!([]);
		let r = Release::parse(&data.to_string()).unwrap();
		assert!(r.is_newer_than(CURRENT_VERSION));
		assert!(r.asset("SHA256SUMS").is_none());
		for key in ["draft", "prerelease", "html_url"] {
			let mut missing = data.clone();
			missing.as_object_mut().unwrap().remove(key);
			assert!(Release::parse(&missing.to_string()).is_err());
		}
	}

	#[test]
	fn rejects_noncanonical_or_unsafe_tags_even_when_urls_match() {
		for tag in [
			"v999.0.0",
			"999.0.0",
			"other-v999.0.0",
			"agent-daw-v999.0",
			"agent-daw-v999.00.0",
			"agent-daw-v999.0.0+build",
			"agent-daw-v999.0.0\n",
			"agent-daw-v999.0.0-../../x",
			"agent-daw-v999.0.0-%2f",
			"agent-daw-v999.0.0-#link",
			"agent-daw-v999.0.0-?x",
			"agent-daw-v18446744073709551616.0.0",
		] {
			let data = json!({
				"tag_name": tag, "html_url": format!("{RELEASES_URL}/tag/{tag}"),
				"draft": false, "prerelease": false
			});
			assert!(Release::parse(&data.to_string()).is_err(), "{tag:?}");
		}
	}

	fn assert_rejected(release: &Release) {
		assert!(release.validate().is_err());
		assert!(Release::parse(&serde_json::to_string(release).unwrap()).is_err());
	}

	#[test]
	fn rejects_untrusted_or_mismatched_release_links_at_check_and_install() {
		let r = Release::parse(&release_json("v999.0.0", false)).unwrap();
		for (from, to) in [
			("https://", "http://"),
			("github.com", "github.com.evil.example"),
			("github.com", "user@github.com"),
			("itsoltech", "elsewhere"),
			("agent-daw-v999.0.0", "agent-daw-v998.0.0"),
			("/releases/", "/other/../releases/"),
		] {
			let mut page = r.clone();
			page.html_url = page.html_url.replace(from, to);
			assert_rejected(&page);
			let mut asset = r.clone();
			asset.assets[0].url = asset.assets[0].url.replace(from, to);
			assert_rejected(&asset);
		}
		let mut mismatched = r;
		mismatched.assets[0].url = mismatched.assets[1].url.clone();
		assert_rejected(&mismatched);
	}

	#[test]
	fn rejects_ambiguous_and_unsafe_filenames() {
		let r = Release::parse(&release_json("v999.0.0", false)).unwrap();
		for name in [
			"",
			".",
			"..",
			"../x",
			"x/y",
			"x\\y",
			"x%2fy",
			"x#y",
			"x?y",
			"x\n",
			"SHA256SUMS",
			"sha256sums",
		] {
			let mut bad = r.clone();
			bad.assets[0].name = name.into();
			bad.assets[0].url = format!("{RELEASES_URL}/download/{}/{name}", r.tag);
			assert_rejected(&bad);
		}
	}

	#[test]
	fn notes_are_cut_at_a_line() {
		let mut r = Release::parse(&release_json("v1.0.0", false)).unwrap();
		r.body = Some("line one\nline two\nline three".into());
		assert_eq!(
			r.notes_excerpt(100),
			("line one\nline two\nline three".into(), false)
		);
		assert_eq!(r.notes_excerpt(20), ("line one\nline two…".into(), true));
		r.body = None;
		assert_eq!(r.notes_excerpt(10).0, "");
	}
}
