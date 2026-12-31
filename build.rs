fn main() {
	const ICON: &str = "packaging/icons/cadenza.ico";
	println!("cargo:rerun-if-changed={ICON}");
	if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
		let mut res = winresource::WindowsResource::new();
		res.set_icon(ICON)
			.set("ProductName", "Agent DAW")
			.set("FileDescription", "Agent DAW");
		if let Err(error) = res.compile() {
			if cfg!(windows) {
				panic!("Windows resources: {error}");
			}
			println!("cargo:warning=Cross-build without Windows icon: {error}");
		}
	}
}
