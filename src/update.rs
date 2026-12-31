//! Terminal-only, blocking update command. Checks never probe or modify the installation.
use anyhow::{Context as _, Result, bail};
use cadenza_update::{
    Context, Fetcher, HttpFetcher, InstallKind, Prepared, Progress, RealProbe, Release, UpdateError,
};
use serde_json::{Value, json};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const HELP: &str = "agent-daw [--json] update [--check | --install | --help]

  --check    Check GitHub for a newer stable Agent DAW release (default).
  --install  Download, verify and install the latest stable release if newer.
  --help     Show this help without contacting GitHub.

Save your projects and close Agent DAW before running agent-daw update --install.";

pub(crate) fn run(args: &[String]) -> Result<Value> {
    run_with(args, HttpFetcher::new)
}

fn run_with<F: Fetcher>(
    args: &[String],
    connect: impl FnOnce() -> Result<F, UpdateError>,
) -> Result<Value> {
    let install = match args {
        [] => false,
        [arg] if arg == "--check" => false,
        [arg] if arg == "--install" => true,
        [arg] if matches!(arg.as_str(), "--help" | "-h") => return Ok(json!({"text": HELP})),
        _ => bail!("Expected agent-daw update [--check | --install | --help]"),
    };
    let fetcher = connect()?;
    let release = match cadenza_update::check(&fetcher) {
        Ok(release) => release,
        Err(UpdateError::NoRelease) => return Ok(no_release()),
        Err(error) => return Err(error.into()),
    };
    let version = release.version().context("invalid release version")?;
    if release.draft || release.prerelease || version.is_prerelease() {
        return Ok(no_release());
    }
    let latest = version.to_string();
    let (status, text) = if !release.is_newer_than(CURRENT) {
        (
            "up_to_date",
            format!("Agent DAW {CURRENT} is up to date (latest stable release {latest})."),
        )
    } else if install {
        install_release(&release, &latest, &fetcher)?
    } else {
        (
            "available",
            format!(
                "Agent DAW {latest} is available (running {CURRENT}). {}\n\
                 Save your projects and close Agent DAW, then run agent-daw update --install.",
                release.html_url
            ),
        )
    };
    Ok(json!({
        "status": status,
        "current_version": CURRENT,
        "latest_version": latest,
        "release_url": release.html_url,
        "text": text
    }))
}

fn no_release() -> Value {
    json!({
        "status": "no_release",
        "current_version": CURRENT,
        "latest_version": null,
        "text": format!("No stable Agent DAW release is available. Running {CURRENT}.")
    })
}

fn install_release(
    release: &Release,
    latest: &str,
    fetcher: &dyn Fetcher,
) -> Result<(&'static str, String)> {
    let ctx = Context::current().context("locating this Agent DAW executable")?;
    let kind = cadenza_update::detect(&ctx, &RealProbe);
    if let InstallKind::Manual(reason) = kind {
        bail!(
            "Cannot update this copy because {}.\n{}",
            reason.advice(),
            release.html_url
        );
    }

    let work = tempfile::tempdir().context("creating a temporary update directory")?;
    let prepared =
        cadenza_update::install(&kind, release, fetcher, work.path(), &Progress::default())?;
    cadenza_update::finish(&prepared)?;
    match &prepared {
        Prepared::Restart { .. } | Prepared::Swap { .. } => {
            Ok(("installed", format!("Updated Agent DAW to {latest}.")))
        }
        Prepared::RunInstaller { .. } | Prepared::WindowsZip { .. } => {
            cadenza_update::launch(&prepared, None, false)
                .context("starting the Windows update")?;
            Ok((
                "installer_started",
                format!(
                    "Started the Agent DAW {latest} update. Wait for it to finish before reopening Agent DAW."
                ),
            ))
        }
        Prepared::OpenFile { .. } => {
            cadenza_update::launch(&prepared, None, false).context("opening the disk image")?;
            Ok((
                "disk_image_opened",
                format!(
                    "Opened the Agent DAW {latest} disk image. Drag Agent DAW.app to Applications to finish."
                ),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    struct Fake(Option<Value>);

    fn release(version: &str) -> Value {
        let tag = format!("agent-daw-v{version}");
        json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/itsoltech/agent-daw/releases/tag/{tag}"),
            "draft": false,
            "prerelease": false,
            "assets": []
        })
    }

    impl Fetcher for Fake {
        fn text(&self, url: &str) -> Result<String, UpdateError> {
            assert_eq!(url, cadenza_update::LATEST_URL);
            Ok(self.0.as_ref().ok_or(UpdateError::NoRelease)?.to_string())
        }

        fn download(&self, _: &str, _: &Path, _: &Progress) -> Result<(), UpdateError> {
            panic!("unexpected download")
        }
    }

    #[test]
    fn help_and_invalid_arguments_never_connect() {
        let offline = || -> Result<Fake, UpdateError> { panic!("unexpected connection") };
        assert_eq!(run_with(&["--help".into()], offline).unwrap()["text"], HELP);
        for args in [
            &["--install", "--check"][..],
            &["--install", "--install"],
            &["--install", "--help"],
            &["--install=true"],
            &["--feed=https://example.invalid"],
            &["--install", "--url", "https://example.invalid"],
            &["--install", "--path", "somewhere"],
            &["--install", "--version", "1.0.0"],
            &["--install", "1.0.0"],
            &["--", "--install"],
        ] {
            let argv = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            assert!(run_with(&argv, offline).is_err(), "{args:?}");
        }
    }

    #[test]
    fn check_is_the_default_and_only_reports_the_new_version() {
        let newer = || Ok(Fake(Some(release("999.0.0"))));
        let reply = run_with(&[], newer).unwrap();
        assert_eq!(reply, run_with(&["--check".into()], newer).unwrap());
        assert_eq!(reply["status"], "available");
        assert_eq!(reply["current_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(reply["latest_version"], "999.0.0");
        assert!(reply["text"].as_str().unwrap().contains("update --install"));
        // The same fixture has no installable assets. Consent must reach the install path.
        assert!(run_with(&["--install".into()], newer).is_err());
    }

    #[test]
    fn missing_draft_and_prerelease_versions_are_not_advertised_or_installed() {
        let mut draft = release("999.0.0");
        draft["draft"] = json!(true);
        let mut prerelease = release("999.0.0");
        prerelease["prerelease"] = json!(true);
        for metadata in [
            None,
            Some(draft),
            Some(prerelease),
            Some(release("999.0.0-rc.1")),
        ] {
            for flag in ["--check", "--install"] {
                let reply = run_with(&[flag.into()], || Ok(Fake(metadata.clone()))).unwrap();
                assert_eq!(reply["status"], "no_release");
                assert_eq!(reply["latest_version"], Value::Null);
                assert!(reply.get("release_url").is_none());
            }
        }
    }

    #[test]
    fn install_never_downgrades() {
        let older = run_with(&["--install".into()], || Ok(Fake(Some(release("0.0.0"))))).unwrap();
        assert_eq!(older["status"], "up_to_date");
        assert_eq!(older["latest_version"], "0.0.0");
    }
}
