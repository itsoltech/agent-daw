//! Match packaging/macos/verify.sh. Get the Developer ID team from the
//! running product and verify it against Apple's certificate requirements.

use super::{APP, directory, regular, run};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CODESIGN: &str = "/usr/bin/codesign";
const HDIUTIL: &str = "/usr/bin/hdiutil";
const ID: &str = "com.itsoltech.agent-daw";

fn local_app() -> io::Result<PathBuf> {
	let exe = std::env::current_exe()?.canonicalize()?;
	let app = exe.ancestors().nth(3).filter(|app| {
		app.ends_with(APP)
			&& ["agent-daw", "agent-daw-gui"]
				.iter()
				.any(|name| app.join("Contents/MacOS").join(name) == exe)
	});
	app.map(Path::to_owned)
		.ok_or_else(|| io::Error::other("expected the installed Agent DAW.app"))
}

fn requirement(app: &Path) -> io::Result<String> {
	let info = run(Command::new(CODESIGN)
		.args(["--display", "--verbose=4"])
		.arg(app))?;
	let info = String::from_utf8_lossy(&info.stderr);
	let team = info
		.lines()
		.find_map(|s| s.strip_prefix("TeamIdentifier="))
		.filter(|s| {
			s.len() == 10
				&& s.bytes()
					.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
		})
		.ok_or_else(|| io::Error::other("Agent DAW needs a Developer ID signature to update"))?;
	Ok(format!(
		r#"-R=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "{team}""#
	))
}

fn signed(path: &Path, requirement: &str) -> io::Result<()> {
	run(Command::new(CODESIGN)
		.args(["--verify", "--strict", "--all-architectures", requirement])
		.arg(path))?;
	Ok(())
}

fn product(bundle: &Path, requirement: &str, version: Option<&str>) -> io::Result<()> {
	directory(bundle)?;
	directory(&bundle.join("Contents"))?;
	directory(&bundle.join("Contents/MacOS"))?;
	regular(&bundle.join("Contents/Info.plist"))?;
	regular(&bundle.join("Contents/MacOS/agent-daw-gui"))?;
	let cli = bundle.join("Contents/MacOS/agent-daw");
	regular(&cli)?;
	signed(&cli, requirement)?;
	signed(bundle, &format!(r#"{requirement} and identifier "{ID}""#))?;
	run(Command::new(CODESIGN)
		.args(["--verify", "--deep", "--strict", "--all-architectures"])
		.arg(bundle))?;
	let plist = run(Command::new("/usr/bin/plutil")
		.args(["-convert", "json", "-o", "-"])
		.arg(bundle.join("Contents/Info.plist")))?;
	let fields: serde_json::Value = serde_json::from_slice(&plist.stdout)?;
	check_identity(&fields, version)
}

fn check_identity(fields: &serde_json::Value, version: Option<&str>) -> io::Result<()> {
	if fields["CFBundleIdentifier"] != ID || fields["CFBundleExecutable"] != "agent-daw-gui" {
		return Err(io::Error::other("unexpected Agent DAW bundle identity"));
	}
	if let Some(version) = version
		&& (fields["CFBundleVersion"] != version || fields["CFBundleShortVersionString"] != version)
	{
		return Err(io::Error::other(
			"Agent DAW bundle version does not match the release",
		));
	}
	Ok(())
}

fn notarized(path: &Path, dmg: bool) -> io::Result<()> {
	let mut cmd = Command::new("/usr/sbin/spctl");
	cmd.args(["--assess", "--verbose=4", "--type"]);
	if dmg {
		cmd.args(["open", "--context", "context:primary-signature"]);
	} else {
		cmd.arg("execute");
	}
	let out = run(cmd.arg(path))?;
	if !String::from_utf8_lossy(&out.stderr)
		.lines()
		.any(|s| s == "source=Notarized Developer ID")
	{
		return Err(io::Error::other("Gatekeeper did not confirm notarization"));
	}
	Ok(())
}

/// Never recursively clean a mount point, even when detach fails.
struct Mount {
	path: PathBuf,
	attached: bool,
}

impl Mount {
	fn detach(&mut self) -> io::Result<()> {
		if std::mem::take(&mut self.attached) {
			run(Command::new(HDIUTIL)
				.args(["detach", "-quiet"])
				.arg(&self.path))
			.map_err(|e| {
				io::Error::other(format!("could not detach {}: {e}", self.path.display()))
			})?;
			let _ = fs::remove_dir(&self.path);
		}
		Ok(())
	}
}

impl Drop for Mount {
	fn drop(&mut self) {
		let _ = self.detach();
	}
}

/// Also mount and assess the contained app when we can only open the DMG.
pub(super) fn prepare(
	asset: &Path,
	version: &str,
	replace: Option<&Path>,
	staged: Option<&Path>,
) -> io::Result<()> {
	let local = local_app()?;
	if let Some(current) = replace
		&& current.canonicalize()? != local
	{
		return Err(io::Error::other("cannot replace another application"));
	}
	let requirement = requirement(&local)?;
	product(&local, &requirement, None)?;
	regular(asset)?;
	let dmg = asset.canonicalize()?;
	signed(&dmg, &requirement)?;
	notarized(&dmg, true)?;
	let path = tempfile::Builder::new()
		.permissions(fs::Permissions::from_mode(0o700))
		.tempdir()?
		.keep();
	run(Command::new(HDIUTIL)
		.args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"])
		.arg(&path)
		.arg(&dmg))
	.inspect_err(|_| {
		let _ = fs::remove_dir(&path);
	})?;
	let mut mount = Mount {
		path,
		attached: true,
	};
	let source = mount.path.join(APP);
	product(&source, &requirement, Some(version))?;
	notarized(&source, false)?;
	if let Some(staged) = staged {
		run(Command::new("/usr/bin/ditto").arg(source).arg(staged))?;
		product(staged, &requirement, Some(version))?;
		notarized(staged, false)?;
	}
	mount.detach()
}

#[test]
fn new_bundle_must_match_the_release_and_launcher() {
	let fields = serde_json::json!({
		"CFBundleIdentifier": ID, "CFBundleExecutable": "agent-daw-gui",
		"CFBundleVersion": "1.2.3", "CFBundleShortVersionString": "1.2.3",
	});
	check_identity(&fields, None).unwrap();
	check_identity(&fields, Some("1.2.3")).unwrap();
	for key in [
		"CFBundleIdentifier",
		"CFBundleExecutable",
		"CFBundleVersion",
		"CFBundleShortVersionString",
	] {
		let mut wrong = fields.clone();
		wrong[key] = "other".into();
		assert!(check_identity(&wrong, Some("1.2.3")).is_err());
	}
}

/// Drag-installed apps have no install.sh inventory. Even a valid signature
/// can exclude files such as .DS_Store. Only replace the expected binaries,
/// metadata and resources actually listed in the signed resource envelope.
pub(super) fn check_seal(root: &Path, inventory: &str) -> io::Result<()> {
	let out = run(Command::new("/usr/bin/plutil")
		.args(["-extract", "files2", "xml1", "-o", "-"])
		.arg(root.join("Contents/_CodeSignature/CodeResources")))?;
	check_items(&String::from_utf8_lossy(&out.stdout), inventory)
}

fn check_items(seal: &str, inventory: &str) -> io::Result<()> {
	for line in inventory.lines() {
		let dir = line.starts_with('.');
		let path = if dir {
			line.strip_prefix("./").unwrap_or(line)
		} else {
			line.split_once("  ./").unwrap().1
		};
		match (dir, path) {
			(true, "." | "Contents" | "Contents/MacOS" | "Contents/_CodeSignature")
			| (
				false,
				"Contents/Info.plist"
				| "Contents/MacOS/agent-daw"
				| "Contents/MacOS/agent-daw-gui"
				// stapler adds the notarization ticket *after* code signing.
				// It is separate from the resource envelope below.
				| "Contents/CodeResources"
				| "Contents/_CodeSignature/CodeResources",
			) => continue,
			_ => {}
		}
		if let Some(resource) = path.strip_prefix("Contents/Resources") {
			let escaped = resource
				.replace('&', "&amp;")
				.replace('<', "&lt;")
				.replace('>', "&gt;");
			let suffix = if dir { "/" } else { "</key>" };
			if (resource.is_empty() || resource.starts_with('/'))
				&& seal.contains(&format!("<key>Resources{escaped}{suffix}"))
			{
				continue;
			}
		}
		return Err(io::Error::other(format!(
			"unexpected item in Agent DAW.app: {path}"
		)));
	}
	Ok(())
}

#[test]
fn receiptless_bundle_only_allows_sealed_resources_and_known_metadata() {
	let seal = "<key>Resources/samples/Kit 1.flac</key>";
	let inventory = ".\n./Contents\n./Contents/Resources\n./Contents/Resources/samples\nhash  ./Contents/Resources/samples/Kit 1.flac\n";
	check_items(seal, inventory).unwrap();
	let inventory = format!(
		"{inventory}hash  ./Contents/CodeResources\nhash  ./Contents/_CodeSignature/CodeResources\n"
	);
	check_items(seal, &inventory).unwrap();
	for extra in [
		"./Contents/CodeResources",
		"hash  ./Contents/CodeResources.bak",
		"hash  ./Contents/Resources/CodeResources",
		"./Contents/Resources/empty",
		"hash  ./Contents/Resources/samples/Kit 1",
		"hash  ./Contents/Resources/.DS_Store",
		"hash  ./Contents/MacOS/notes",
		"hash  ./song.cdz",
	] {
		assert!(check_items(seal, &format!("{inventory}{extra}\n")).is_err());
	}
}
