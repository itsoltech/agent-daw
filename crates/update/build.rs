fn main() {
	let path = "../../Cargo.toml";
	println!("cargo:rerun-if-changed={path}");
	let manifest: toml::Table = std::fs::read_to_string(path).unwrap().parse().unwrap();
	let version = manifest["package"]["version"].as_str().unwrap();
	println!("cargo:rustc-env=AGENT_DAW_VERSION={version}");
}
