//! How this copy of Agent DAW was installed, which decides how (or whether) it updates
//! itself and which release asset it needs.

use std::path::{Path, PathBuf};

/// The platforms releases are built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
	Linux,
	Windows,
	MacOs,
	Other,
}

impl Os {
	pub fn current() -> Self {
		if cfg!(target_os = "linux") {
			Self::Linux
		} else if cfg!(windows) {
			Self::Windows
		} else if cfg!(target_os = "macos") {
			Self::MacOs
		} else {
			Self::Other
		}
	}
}

/// Why an install cannot update itself (the user updates it the way it was installed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualReason {
	/// Running from a cargo `target/` folder.
	Development,
	/// Under `/usr` or `/opt` (a distribution or AUR package).
	PackageManager,
	/// The install folder cannot be written by this user.
	ReadOnly,
	/// Not laid out like an install from a release (unpacked by hand, `cargo install`...).
	Unmanaged,
	/// No release builds for this OS / CPU.
	Unsupported,
}

impl ManualReason {
	/// What the user does instead (English; the app has its own translated texts).
	pub fn advice(self) -> &'static str {
		match self {
			Self::Development => "this is a development build; update it with git and cargo",
			Self::PackageManager => {
				"this copy is managed by a package manager; update it with that package manager"
			}
			Self::ReadOnly => {
				"the install folder is not writable by this user; update it the way it was installed"
			}
			Self::Unmanaged => {
				"this copy was not installed from a release package; download the new release by hand"
			}
			Self::Unsupported => {
				"there are no release builds for this system; build the new version from source"
			}
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
	/// The Linux AppImage at this path (`$APPIMAGE`): replaced by the new one.
	AppImage {
		file: PathBuf,
	},
	/// Editor-only offer of a fresh AppImage under ~/Applications.
	LinuxPersonal,
	/// The Linux tar.gz unpacked by `install.sh` in this folder: swapped for the new one.
	Folder {
		dir: PathBuf,
	},
	/// An Inno Setup installation.
	WindowsInstaller,
	/// An owned install.ps1 installation with a receipt.
	WindowsZip {
		dir: PathBuf,
	},
	/// Editor-only offer of a fresh portable ZIP under LocalAppData.
	WindowsPersonal,
	/// macOS, a bundle whose containing directory is writable.
	MacApp {
		bundle: PathBuf,
	},
	/// macOS, a read-only location. The editor can offer a personal copy.
	MacDmg,
	Manual(ManualReason),
}

impl InstallKind {
	/// Whether "Download and install" does the whole job (else the user is pointed at the
	/// release page or their package manager).
	pub fn can_download(&self) -> bool {
		!matches!(self, Self::Manual(_))
	}

	/// The release asset this install needs, for release version `version` (no `v`).
	pub fn asset_name(&self, version: &str) -> Option<String> {
		let suffix = match self {
			Self::AppImage { .. } | Self::LinuxPersonal => "linux-x86_64.AppImage",
			Self::Folder { .. } => "linux-x86_64.tar.gz",
			Self::WindowsInstaller => "windows-x86_64-setup.exe",
			Self::WindowsZip { .. } | Self::WindowsPersonal => "windows-x86_64.zip",
			Self::MacApp { .. } | Self::MacDmg => "macos-universal.dmg",
			Self::Manual(_) => return None,
		};
		Some(format!("agent-daw-{version}-{suffix}"))
	}
}

/// File system questions [`detect`] asks (faked in tests).
pub trait Probe {
	fn exists(&self, path: &Path) -> bool;
	/// Whether this user can stage an update in the folder `dir`.
	fn writable(&self, dir: &Path) -> bool;
}

pub struct RealProbe;

impl Probe for RealProbe {
	fn exists(&self, path: &Path) -> bool {
		path.is_file() && !path.is_symlink()
	}

	fn writable(&self, dir: &Path) -> bool {
		// macOS ACLs can grant "add_file" and "add_subdirectory" separately.
		#[cfg(target_os = "macos")]
		{
			crate::unix::staging_dir(dir).is_ok()
		}
		#[cfg(not(target_os = "macos"))]
		tempfile::NamedTempFile::new_in(dir).is_ok()
	}
}

/// What [`detect`] looks at.
#[derive(Debug, Clone)]
pub struct Context {
	pub os: Os,
	/// `std::env::consts::ARCH`.
	pub arch: String,
	/// The running executable, symlinks resolved.
	pub exe: PathBuf,
	/// `$APPIMAGE` (set by the AppImage runtime to the image file).
	pub appimage: Option<PathBuf>,
}

impl Context {
	pub fn current() -> std::io::Result<Self> {
		let exe = std::env::current_exe()?;
		let exe = cadenza_core::paths::real_path(&exe).unwrap_or(exe);
		let var = |k: &str| {
			std::env::var_os(k)
				.filter(|v| !v.is_empty())
				.map(PathBuf::from)
		};
		Ok(Self {
			os: Os::current(),
			arch: std::env::consts::ARCH.to_string(),
			// Ignore APPIMAGE inherited by processes started from another AppImage.
			appimage: var("APPIMAGE").filter(|p| {
				p.is_absolute()
					&& p.is_file() && !p.is_symlink()
					&& var("APPDIR")
						.and_then(|d| d.canonicalize().ok())
						.is_some_and(|d| exe.parent() == Some(d.join("usr/bin").as_path()))
			}),
			exe,
		})
	}
}

/// Running from `target/{debug,release}` (or `target/<triple>/...`).
fn is_dev_build(exe: &Path) -> bool {
	let Some(dir) = exe.parent() else {
		return false;
	};
	let profile = dir.file_name().and_then(|n| n.to_str());
	matches!(profile, Some("debug" | "release"))
		&& dir
			.ancestors()
			.skip(1)
			.take(2)
			.any(|a| a.file_name().is_some_and(|n| n == "target"))
}

/// The GUI can ask before creating a separate copy. A user-unpacked release
/// has no trustworthy deletion inventory, so leave that folder intact.
pub fn detect_for_editor(ctx: &Context, probe: &dyn Probe) -> InstallKind {
	use InstallKind::*;
	let kind = detect(ctx, probe);
	if !matches!(
		kind,
		Manual(ManualReason::ReadOnly | ManualReason::Unmanaged)
	) {
		return kind;
	}
	let Some(dir) = ctx.exe.parent() else {
		return kind;
	};
	if kind == Manual(ManualReason::Unmanaged) {
		let binaries = match ctx.os {
			Os::Linux => ["agent-daw", "agent-daw-gui"],
			Os::Windows => ["agent-daw.exe", "agent-daw-gui.exe"],
			_ => return kind,
		};
		if ctx.arch != "x86_64"
			|| !binaries
				.into_iter()
				.chain(["LICENSE", "licenses/core-pack.json"])
				.all(|name| probe.exists(&dir.join(name)))
		{
			return kind;
		}
	}
	match ctx.os {
		Os::Linux => LinuxPersonal,
		Os::Windows => WindowsPersonal,
		_ => kind,
	}
}

pub fn detect(ctx: &Context, probe: &dyn Probe) -> InstallKind {
	use InstallKind::*;
	use ManualReason::*;
	let x86_64 = ctx.arch == "x86_64";
	if ctx.os == Os::Linux
		&& let Some(file) = &ctx.appimage
	{
		if !x86_64 {
			return Manual(Unsupported);
		}
		return match file.parent() {
			Some(dir) if probe.writable(dir) => AppImage { file: file.clone() },
			_ => Manual(ReadOnly),
		};
	}
	if is_dev_build(&ctx.exe) {
		return Manual(Development);
	}
	let Some(dir) = ctx.exe.parent() else {
		return Manual(Unmanaged);
	};
	match ctx.os {
		Os::Linux => {
			if dir.starts_with("/usr") {
				return Manual(PackageManager);
			}
			#[cfg(unix)]
			let receipt = crate::unix::receipt_path(dir);
			#[cfg(not(unix))]
			let receipt = dir.with_file_name(format!(
				".{}.agent-daw-install",
				dir.file_name().unwrap_or_default().to_string_lossy()
			));
			if !probe.exists(&receipt)
				|| ![
					"agent-daw",
					"agent-daw-gui",
					"LICENSE",
					"agent-daw.desktop",
					"agent-daw.svg",
				]
				.iter()
				.all(|f| probe.exists(&dir.join(f)))
			{
				return if dir.starts_with("/opt") {
					Manual(PackageManager)
				} else {
					Manual(Unmanaged)
				};
			}
			if !x86_64 {
				return Manual(Unsupported);
			}
			let swappable = probe.writable(dir) && dir.parent().is_some_and(|p| probe.writable(p));
			if swappable {
				Folder {
					dir: dir.to_path_buf(),
				}
			} else if dir.starts_with("/opt") {
				Manual(PackageManager)
			} else {
				Manual(ReadOnly)
			}
		}
		Os::Windows => {
			if !x86_64 {
				return Manual(Unsupported);
			}
			if !["agent-daw.exe", "agent-daw-gui.exe"]
				.iter()
				.all(|f| probe.exists(&dir.join(f)))
			{
				return Manual(Unmanaged);
			}
			if probe.exists(&dir.join(".agent-daw-install.json")) {
				if probe.writable(dir) && dir.parent().is_some_and(|p| probe.writable(p)) {
					WindowsZip {
						dir: dir.to_owned(),
					}
				} else {
					Manual(ReadOnly)
				}
			} else if probe.exists(&dir.join("unins000.exe"))
				&& probe.exists(&dir.join("unins000.dat"))
			{
				WindowsInstaller
			} else {
				Manual(Unmanaged)
			}
		}
		Os::MacOs => {
			// .../Agent DAW.app/Contents/MacOS/<exe>
			let bundle = Some(dir)
				.filter(|p| p.file_name().is_some_and(|n| n == "MacOS"))
				.and_then(Path::parent)
				.filter(|c| c.file_name().is_some_and(|n| n == "Contents"))
				.and_then(Path::parent)
				.filter(|b| b.file_name().is_some_and(|e| e == "Agent DAW.app"));
			match bundle {
				// Exchange whole bundles. Never create probe files inside a signed app.
				Some(b) if b.parent().is_some_and(|p| probe.writable(p)) => MacApp {
					bundle: b.to_path_buf(),
				},
				Some(_) => MacDmg,
				None => Manual(Unmanaged),
			}
		}
		Os::Other => Manual(Unsupported),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::HashSet;

	#[derive(Default)]
	struct Fake {
		files: HashSet<PathBuf>,
		writable: HashSet<PathBuf>,
	}

	impl Probe for Fake {
		fn exists(&self, p: &Path) -> bool {
			self.files.contains(p)
		}
		fn writable(&self, d: &Path) -> bool {
			self.writable.contains(d)
		}
	}

	fn ctx(os: Os, exe: &str) -> Context {
		Context {
			os,
			arch: "x86_64".into(),
			exe: exe.into(),
			appimage: None,
		}
	}

	fn fake(files: &[&str], writable: &[&str]) -> Fake {
		Fake {
			files: files.iter().map(PathBuf::from).collect(),
			writable: writable.iter().map(PathBuf::from).collect(),
		}
	}

	#[test]
	fn linux_kinds() {
		let home = "/home/u/.local/opt/agent-daw";
		let shipped = [
			"/home/u/.local/opt/agent-daw/agent-daw",
			"/home/u/.local/opt/agent-daw/agent-daw-gui",
			"/home/u/.local/opt/agent-daw/LICENSE",
			"/home/u/.local/opt/agent-daw/agent-daw.desktop",
			"/home/u/.local/opt/agent-daw/agent-daw.svg",
			"/home/u/.local/opt/.agent-daw.agent-daw-install",
		];
		let exe = format!("{home}/agent-daw-gui");
		let c = ctx(Os::Linux, &exe);
		assert_eq!(
			detect(&c, &fake(&shipped, &[home, "/home/u/.local/opt"])),
			InstallKind::Folder { dir: home.into() }
		);
		assert_eq!(
			detect(&c, &fake(&shipped, &[home])),
			InstallKind::Manual(ManualReason::ReadOnly)
		);
		assert_eq!(
			detect(&c, &fake(&shipped[..2], &[home, "/home/u/.local/opt"])),
			InstallKind::Manual(ManualReason::Unmanaged)
		);
		let mut arm = c.clone();
		arm.arch = "aarch64".into();
		assert_eq!(
			detect(&arm, &fake(&shipped, &[home, "/home/u/.local/opt"])),
			InstallKind::Manual(ManualReason::Unsupported)
		);
		let aur = [
			"/opt/agent-daw/agent-daw",
			"/opt/agent-daw/agent-daw-gui",
			"/opt/agent-daw/LICENSE",
		];
		assert_eq!(
			detect(
				&ctx(Os::Linux, "/opt/agent-daw/agent-daw-gui"),
				&fake(&aur, &[])
			),
			InstallKind::Manual(ManualReason::PackageManager)
		);
		assert_eq!(
			detect(
				&ctx(Os::Linux, "/usr/bin/agent-daw-gui"),
				&fake(&[], &["/usr/bin"])
			),
			InstallKind::Manual(ManualReason::PackageManager)
		);
		assert_eq!(
			detect(
				&ctx(
					Os::Linux,
					"/home/u/src/agent-daw/target/release/agent-daw-gui"
				),
				&fake(&[], &["/home/u/src/agent-daw/target/release"])
			),
			InstallKind::Manual(ManualReason::Development)
		);
		assert_eq!(
			detect(
				&ctx(
					Os::Linux,
					"/w/target/x86_64-unknown-linux-gnu/debug/agent-daw"
				),
				&fake(&[], &[])
			),
			InstallKind::Manual(ManualReason::Development)
		);
	}

	#[test]
	fn only_the_editor_offers_a_separate_copy_for_unpacked_release_layouts() {
		for (os, binaries, personal) in [
			(
				Os::Linux,
				["agent-daw", "agent-daw-gui"],
				InstallKind::LinuxPersonal,
			),
			(
				Os::Windows,
				["agent-daw.exe", "agent-daw-gui.exe"],
				InstallKind::WindowsPersonal,
			),
		] {
			let dir = Path::new("/home/u/extracted");
			let c = ctx(os, dir.join(binaries[1]).to_str().unwrap());
			let mut probe = Fake::default();
			probe.files.extend(binaries.map(|name| dir.join(name)));
			assert_eq!(
				detect_for_editor(&c, &probe),
				InstallKind::Manual(ManualReason::Unmanaged)
			);
			probe
				.files
				.extend(["LICENSE", "licenses/core-pack.json"].map(|name| dir.join(name)));
			assert_eq!(detect_for_editor(&c, &probe), personal);
			assert_eq!(
				detect(&c, &probe),
				InstallKind::Manual(ManualReason::Unmanaged)
			);
		}
		let system = ctx(Os::Linux, "/usr/bin/agent-daw-gui");
		assert_eq!(
			detect_for_editor(&system, &Fake::default()),
			InstallKind::Manual(ManualReason::PackageManager)
		);
	}

	#[test]
	fn appimage_wins_on_linux() {
		let mut c = ctx(Os::Linux, "/tmp/.mount_cadXYZ/usr/bin/agent-daw-gui");
		c.appimage = Some("/home/u/Apps/agent-daw.AppImage".into());
		assert_eq!(
			detect(&c, &fake(&[], &["/home/u/Apps"])),
			InstallKind::AppImage {
				file: "/home/u/Apps/agent-daw.AppImage".into()
			}
		);
		assert_eq!(
			detect(&c, &fake(&[], &[])),
			InstallKind::Manual(ManualReason::ReadOnly)
		);
		assert_eq!(
			detect_for_editor(&c, &Fake::default()),
			InstallKind::LinuxPersonal
		);
	}

	#[test]
	fn windows_kinds() {
		let dir = PathBuf::from("C:/Users/u/AppData/Local/Programs/Agent DAW");
		let exe = dir.join("agent-daw-gui.exe");
		let c = ctx(Os::Windows, exe.to_str().unwrap());
		let mut probe = fake(&[], &[]);
		for file in ["agent-daw.exe", "agent-daw-gui.exe"] {
			probe.files.insert(dir.join(file));
		}
		assert_eq!(
			detect(&c, &probe),
			InstallKind::Manual(ManualReason::Unmanaged)
		);
		probe.files.insert(dir.join("unins000.exe"));
		probe.files.insert(dir.join("unins000.dat"));
		assert_eq!(detect(&c, &probe), InstallKind::WindowsInstaller);
		probe.files.insert(dir.join(".agent-daw-install.json"));
		assert_eq!(detect_for_editor(&c, &probe), InstallKind::WindowsPersonal);
		assert_eq!(
			detect(&c, &probe),
			InstallKind::Manual(ManualReason::ReadOnly)
		);
		probe
			.writable
			.extend([dir.clone(), dir.parent().unwrap().to_owned()]);
		assert_eq!(detect(&c, &probe), InstallKind::WindowsZip { dir });
	}

	#[test]
	fn mac_kinds() {
		let c = ctx(
			Os::MacOs,
			"/Applications/Agent DAW.app/Contents/MacOS/agent-daw-gui",
		);
		assert_eq!(
			detect(&c, &fake(&[], &["/Applications"])),
			InstallKind::MacApp {
				bundle: "/Applications/Agent DAW.app".into()
			}
		);
		assert_eq!(detect(&c, &fake(&[], &[])), InstallKind::MacDmg);
		assert_eq!(
			detect(
				&ctx(
					Os::MacOs,
					"/Volumes/Agent DAW/Agent DAW.app/Contents/MacOS/agent-daw-gui"
				),
				&fake(&[], &["/Applications"]),
			),
			InstallKind::MacDmg
		);
		assert_eq!(
			detect(&c, &fake(&[], &["/Applications/Agent DAW.app"])),
			InstallKind::MacDmg
		);
		assert_eq!(
			detect(
				&ctx(Os::MacOs, "/opt/homebrew/bin/agent-daw"),
				&fake(&[], &[])
			),
			InstallKind::Manual(ManualReason::Unmanaged)
		);
	}

	#[test]
	fn asset_per_kind() {
		let v = "0.4.0";
		let name = |k: InstallKind| k.asset_name(v);
		assert_eq!(
			name(InstallKind::AppImage { file: "/a".into() }).unwrap(),
			"agent-daw-0.4.0-linux-x86_64.AppImage"
		);
		assert_eq!(
			name(InstallKind::Folder { dir: "/a".into() }).unwrap(),
			"agent-daw-0.4.0-linux-x86_64.tar.gz"
		);
		assert_eq!(
			name(InstallKind::WindowsInstaller).unwrap(),
			"agent-daw-0.4.0-windows-x86_64-setup.exe"
		);
		assert_eq!(
			name(InstallKind::MacDmg).unwrap(),
			"agent-daw-0.4.0-macos-universal.dmg"
		);
		assert_eq!(name(InstallKind::Manual(ManualReason::Development)), None);
	}
}
