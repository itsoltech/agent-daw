//! This legacy executable is not included in Agent DAW release packages.

pub fn run(_check_only: bool) -> anyhow::Result<()> {
	println!(
		"This Cadenza CLI is a source build. Update it from source. For Agent DAW, use agent-daw update."
	);
	Ok(())
}
