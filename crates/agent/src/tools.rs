//! Bridge from model tool calls to the in-process Agent DAW tools. Session policy limits
//! model-supplied file paths, third-party plugin operations and access to the transport.

use std::path::{Component, Path, PathBuf};

use cadenza_mcp::CadenzaServer;
use serde_json::{Map, Value};

use crate::types::{ToolCall, ToolSpec};

/// Tools not offered to the embedded agent: it runs headless and cannot hear playback
/// (in the app, playback belongs to the user's transport).
const HIDDEN_TOOLS: &[&str] = &["play", "stop", "transport_status", "restart_plugins"];
/// Also hidden when working on the user's open project: replacing the document would
/// throw away the user's work and its undo history.
pub const SESSION_HIDDEN_TOOLS: &[&str] = &["new_project", "open_project"];
/// The isolated live editor leaves saving and project-wide file operations to the GUI.
/// User preset access stays private. Explicit factory loads do not read user files.
/// The desktop can separately offer a confirmed save through its own consent dialog.
pub const ISOLATED_HIDDEN_TOOLS: &[&str] = &[
	"new_project",
	"open_project",
	"save_project",
	"scan_plugins",
	"capture_plugin_state",
	"relink_plugins",
	"list_presets",
	"save_preset",
	"collect_files",
	"relink_files",
	"pack_project",
	// These jobs generate additional output paths outside the bridge's path checks.
	"freeze_track",
	"export_stems",
];
/// Tools that only exist to work with third-party plugins.
const PLUGIN_TOOLS: &[&str] = &["scan_plugins", "capture_plugin_state", "relink_plugins"];
/// Tools that never change the project (they don't invalidate an earlier save/render).
const READ_ONLY_TOOLS: &[&str] = &[
	"get_project",
	"knowledge_search",
	"knowledge_get",
	"get_clip_notes",
	"history",
	"list_devices",
	"get_device_info",
	"list_presets",
	"save_preset",
	"scan_plugins",
	"scale_info",
	"analyze_mix",
	"analyze_track",
	"analyze_alignment",
	"analyze_distortion",
	"locate_peaks",
	"review_production",
	"locate_words",
	"analyze_harmony",
	"analyze_album",
	"preview_codec",
	"compare_to_reference",
	"mix_targets",
	"analyze_vocal",
	"get_audio_notes",
	"render",
	"save_project",
	"get_audio_info",
	"export_midi",
	"list_factory_samples",
	"list_missing_files",
	"pack_project",
	"export_stems",
];

/// Formats the `render` tool may write.
const RENDER_EXTENSIONS: &[&str] = &["wav", "flac", "mp3"];
/// Project archive extension for `pack_project`.
const ARCHIVE_EXTENSIONS: &[&str] = &[cadenza_model::files::ARCHIVE_EXTENSION];
/// MIDI file extensions for `import_midi`/`export_midi`.
const MIDI_EXTENSIONS: &[&str] = &["mid", "midi"];

pub use cadenza_core::paths::real_path;
use cadenza_model::files::PROJECT_EXTENSION;

/// A live editor project must never grant the entire volume, home directory
/// or a parent of the home directory to file tools. Pass the canonical root.
pub fn broad_project_root(root: &Path) -> bool {
	root.parent().is_none()
		|| cadenza_core::paths::home_dir()
			.is_some_and(|home| real_path(&home).unwrap_or(home).starts_with(root))
}

/// Reject parent components, drive-relative paths and Windows alternate streams.
/// An absolute path's drive prefix is checked against the root.
fn escapes(raw: &Path) -> bool {
	raw.components().any(|c| match c {
		Component::ParentDir => true,
		Component::Prefix(_) => !raw.is_absolute(),
		#[cfg(windows)]
		Component::Normal(name) => name.to_string_lossy().contains(':'),
		_ => false,
	})
}

/// Where the session may read and write files.
#[derive(Debug, Clone)]
pub struct PathPolicy {
	root: PathBuf,
	default_project: PathBuf,
	default_wav: PathBuf,
	/// User-selected reference paths and their canonical targets.
	extra_reads: Vec<(PathBuf, PathBuf)>,
}

impl PathPolicy {
	/// `root` must exist; it is canonicalized so symlinks can't be used to escape it.
	pub fn new(root: &Path, project_file: &str, wav_file: &str) -> std::io::Result<Self> {
		let root = real_path(root)?;
		Ok(Self {
			default_project: root.join(project_file),
			default_wav: root.join(wav_file),
			root,
			extra_reads: Vec::new(),
		})
	}

	pub fn root(&self) -> &Path {
		&self.root
	}

	pub fn default_project(&self) -> &Path {
		&self.default_project
	}

	pub fn default_wav(&self) -> &Path {
		&self.default_wav
	}

	/// Resolves a model-supplied path (relative to the session folder, or absolute inside
	/// it) and checks its extension. Creates missing parent folders inside the root.
	pub fn resolve(&self, raw: &str, extension: &str) -> Result<PathBuf, String> {
		self.resolve_any(raw, &[extension])
	}

	/// [`PathPolicy::resolve`] accepting any of `extensions` (the first one is suggested
	/// in error messages).
	pub fn resolve_any(&self, raw: &str, extensions: &[&str]) -> Result<PathBuf, String> {
		let extension = extensions.first().copied().unwrap_or("");
		let outside = || {
			format!(
				"path '{raw}' is outside the session folder; use a plain file name such as \
				 'mix.{extension}' (paths are relative to the session folder)"
			)
		};
		let raw_path = Path::new(raw.trim());
		if raw.trim().is_empty() {
			return Err(format!(
				"empty path; use a file name ending in .{extension}"
			));
		}
		if escapes(raw_path) {
			return Err(outside());
		}
		let path = if raw_path.is_absolute() {
			raw_path.to_path_buf()
		} else {
			self.root.join(raw_path)
		};
		if !path.starts_with(&self.root) || path == self.root {
			return Err(outside());
		}
		let ext_ok = path
			.extension()
			.and_then(|e| e.to_str())
			.is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)));
		if !ext_ok {
			let list = extensions
				.iter()
				.map(|x| format!(".{x}"))
				.collect::<Vec<_>>()
				.join(", ");
			return Err(format!("path '{raw}' must end in one of: {list}"));
		}
		let parent = self.create_inside(path.parent().ok_or_else(outside)?)?;
		let path = parent.join(path.file_name().ok_or_else(outside)?);
		if path.is_symlink() {
			return Err(outside());
		}
		Ok(path)
	}

	/// Check each existing ancestor before creating anything below it. Creating the
	/// whole tree first would already write through a link by the time we reject it.
	fn create_inside(&self, path: &Path) -> Result<PathBuf, String> {
		let outside = || format!("folder '{}' is outside the session folder", path.display());
		let relative = path.strip_prefix(&self.root).map_err(|_| outside())?;
		let mut dir = real_path(&self.root).map_err(|e| format!("cannot resolve folder: {e}"))?;
		if dir != self.root || escapes(relative) {
			return Err(outside());
		}
		for component in relative.components() {
			dir.push(component);
			if let Err(e) = std::fs::create_dir(&dir)
				&& e.kind() != std::io::ErrorKind::AlreadyExists
			{
				return Err(format!("cannot create folder: {e}"));
			}
			dir = real_path(&dir).map_err(|e| format!("cannot resolve folder: {e}"))?;
			if !dir.starts_with(&self.root) || !dir.is_dir() {
				return Err(outside());
			}
		}
		Ok(dir)
	}
}

impl PathPolicy {
	/// A folder inside the session folder (relative or absolute; the root itself is
	/// allowed), e.g. where `relink_files` searches.
	pub fn resolve_dir(&self, raw: &str) -> Result<PathBuf, String> {
		let outside = || {
			format!("folder '{raw}' is outside the session folder; use a folder inside it (or '.')")
		};
		let raw_path = Path::new(raw.trim());
		if escapes(raw_path) {
			return Err(outside());
		}
		let path = if raw_path.is_absolute() {
			raw_path.to_path_buf()
		} else {
			self.root.join(raw_path)
		};
		let real = real_path(&path).map_err(|e| format!("cannot open folder '{raw}': {e}"))?;
		if !real.starts_with(&self.root) {
			return Err(outside());
		}
		Ok(real)
	}

	/// [`PathPolicy::resolve_dir`] creating the folder first (output folders).
	pub fn resolve_dir_create(&self, raw: &str) -> Result<PathBuf, String> {
		let raw_path = Path::new(raw.trim());
		let joined = if raw_path.is_absolute() {
			raw_path.to_path_buf()
		} else {
			self.root.join(raw_path)
		};
		self.create_inside(&joined)
	}

	/// Reserve the final component for the delivery writer's exclusive create.
	fn new_output_dir(&self, raw: &str) -> Result<PathBuf, String> {
		let path = Path::new(raw.trim());
		if escapes(path) {
			return Err("output_dir must be inside the session folder".into());
		}
		let leaf = path.file_name().ok_or("choose a new output directory")?;
		let path = self.root.join(path);
		let parent = self.create_inside(path.parent().ok_or("missing output parent")?)?;
		let output = parent.join(leaf);
		if output.is_symlink() || output.exists() {
			return Err("choose a new output directory".into());
		}
		Ok(output)
	}

	/// Lets the session read `path` although it lies outside the root (a reference track
	/// the user chose). Ignored when it does not exist.
	pub fn allow_read(&mut self, path: &Path) {
		if let Ok(real) = real_path(path) {
			self.extra_reads.push((path.to_owned(), real));
		}
	}

	/// An existing file to read: one allowed with [`PathPolicy::allow_read`], else a file in
	/// the session folder with one of `extensions`.
	pub fn resolve_read(&self, raw: &str, extensions: &[&str]) -> Result<PathBuf, String> {
		// Avoid probing arbitrary model-supplied paths (including network shares)
		// before checking whether the user selected them.
		let candidate = Path::new(raw.trim());
		if let Some((_, target)) = self
			.extra_reads
			.iter()
			.find(|(selected, real)| candidate == selected || candidate == real)
			&& let Ok(real) = real_path(candidate)
			&& &real == target
		{
			return Ok(real);
		}
		self.resolve_any(raw, extensions)
	}

	/// A sample for `load_sample`: an audio file in the session folder, or one of the
	/// factory samples (read-only library).
	pub fn resolve_sample(&self, raw: &str) -> Result<PathBuf, String> {
		self.resolve_sample_in(raw, &cadenza_mcp::tools::samples::factory_folder())
	}

	fn resolve_sample_in(&self, raw: &str, factory: &Path) -> Result<PathBuf, String> {
		let extensions = cadenza_mcp::tools::audio::AUDIO_EXTENSIONS;
		let candidate = Path::new(raw.trim());
		if candidate.is_absolute()
			&& !escapes(candidate)
			&& let Ok(root) = real_path(factory)
			&& (candidate.starts_with(factory) || candidate.starts_with(&root))
			&& let Ok(real) = real_path(candidate)
			&& real.starts_with(root)
		{
			return Ok(real);
		}
		self.resolve_any(raw, extensions)
			.map_err(|e| format!("{e}; factory samples (list_factory_samples) are allowed too"))
	}
}

/// Side effects the agent tracks to know when the session's deliverables exist.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
	Saved(PathBuf),
	Rendered {
		path: PathBuf,
		summary: String,
	},
	/// The project changed (an earlier save/render is stale).
	Mutated,
	None,
}

/// The result of one dispatched call, ready to feed back to the model.
#[derive(Debug, Clone)]
pub struct ToolOutcome {
	pub content: String,
	pub is_error: bool,
	pub effect: Effect,
	/// One-line summary for progress displays.
	pub summary: String,
}

pub struct ToolBridge {
	server: CadenzaServer,
	policy: PathPolicy,
	allow_plugins: bool,
	/// Hidden on top of [`HIDDEN_TOOLS`].
	hidden: &'static [&'static str],
	max_result_chars: usize,
	specs: Vec<ToolSpec>,
}

impl ToolBridge {
	pub fn new(
		server: CadenzaServer,
		policy: PathPolicy,
		allow_plugins: bool,
		max_result_chars: usize,
	) -> Self {
		Self::with_hidden(server, policy, allow_plugins, max_result_chars, &[])
	}

	/// A bridge that also hides `hidden` tools (e.g. [`SESSION_HIDDEN_TOOLS`]).
	pub fn with_hidden(
		server: CadenzaServer,
		policy: PathPolicy,
		allow_plugins: bool,
		max_result_chars: usize,
		hidden: &'static [&'static str],
	) -> Self {
		let specs = server
			.tool_definitions()
			.into_iter()
			.filter(|d| offered(&d.name, allow_plugins) && !hidden.contains(&d.name.as_str()))
			.map(|d| {
				let mut parameters = sanitize_schema(d.input_schema);
				if d.name == "list_devices" {
					parameters["properties"]["compact"]["default"] = Value::Bool(true);
				}
				let description = if d.name == "load_preset" && hidden.contains(&"list_presets") {
					parameters["properties"]["source"] =
						serde_json::json!({"type":"string","enum":["factory"]});
					parameters["properties"]["name"]["description"] =
						Value::from("Factory preset name from get_device_info.");
					"Load a built-in factory patch from get_device_info into an existing device. \
					 Replaces parameters, modulation and sample zones in one undo step. \
					 Only source=factory is allowed."
						.into()
				} else {
					describe(&d.name, d.description)
				};
				ToolSpec {
					name: d.name,
					parameters,
					description,
				}
			})
			.collect();
		Self {
			server,
			policy,
			allow_plugins,
			hidden,
			max_result_chars,
			specs,
		}
	}

	/// Changes where files may be read and written (the open project's folder moves
	/// with "Save As").
	pub fn set_policy(&mut self, policy: PathPolicy) {
		self.policy = policy;
	}

	/// Tools offered to the model, sorted by name (stable across sessions).
	pub fn specs(&self) -> &[ToolSpec] {
		&self.specs
	}

	pub(crate) fn add_session_tool(&mut self, spec: ToolSpec) {
		if let Err(index) = self.specs.binary_search_by(|s| s.name.cmp(&spec.name)) {
			self.specs.insert(index, spec);
		}
	}

	pub fn policy(&self) -> &PathPolicy {
		&self.policy
	}

	pub fn server(&self) -> &CadenzaServer {
		&self.server
	}

	/// Validates, rewrites (paths) and dispatches one call.
	pub async fn call(&self, call: &ToolCall) -> ToolOutcome {
		self.call_with_result(call).await.0
	}

	/// Keep the original MCP value until observers have seen it. The model's
	/// size-limited text can end mid-JSON.
	pub(crate) async fn call_with_result(&self, call: &ToolCall) -> (ToolOutcome, Option<Value>) {
		let args = match parse_arguments(&call.arguments) {
			Ok(args) => args,
			Err(message) => return (self.error(message), None),
		};
		self.dispatch_with_result(&call.name, args).await
	}

	/// Also apply policy to the harness's automatic final save and render.
	pub async fn dispatch(&self, name: &str, args: Value) -> ToolOutcome {
		self.dispatch_with_result(name, args).await.0
	}

	pub(crate) async fn dispatch_with_result(
		&self,
		name: &str,
		args: Value,
	) -> (ToolOutcome, Option<Value>) {
		let args = match self.apply_policy(name, args) {
			Ok(args) => args,
			Err(message) => return (self.error(message), None),
		};
		let path_arg = args.get("path").and_then(Value::as_str).map(PathBuf::from);
		match self.server.call_tool_json(name, args).await {
			Ok(mut value) => {
				let effect = match (name, path_arg) {
					("save_project", Some(path)) => Effect::Saved(path),
					("render", Some(path)) => Effect::Rendered {
						summary: loudness_summary(&value),
						path,
					},
					_ if READ_ONLY_TOOLS.contains(&name) => Effect::None,
					("map_stress" | "edit_breaths", _) if value["applied"] == false => Effect::None,
					_ => Effect::Mutated,
				};
				let content = if matches!(name, "list_devices" | "list_presets") {
					let presets = name == "list_presets";
					let Some(page) = catalog_page(&mut value, self.max_result_chars, presets)
					else {
						let message = if presets {
							"Preset details exceed the result limit. Try an unfiltered list for names."
						} else {
							"Device details exceed the result limit. Use compact=true \
							 or get_device_info with a narrower param_query."
						};
						return (self.error(message.into()), None);
					};
					page
				} else {
					compact(&value)
				};
				let summary = match &effect {
					Effect::Rendered { summary, .. } => summary.clone(),
					_ if name == "analyze_mix" => loudness_summary(&value),
					_ => crate::observer::clip(&content, 140),
				};
				let outcome = ToolOutcome {
					content: self.truncate(content),
					is_error: false,
					effect,
					summary,
				};
				(outcome, Some(value))
			}
			Err(message) => (self.error(message), None),
		}
	}

	/// A call the harness refuses without running it (an error result with `message`).
	pub fn refusal(&self, message: String) -> ToolOutcome {
		self.error(message)
	}

	fn error(&self, message: String) -> ToolOutcome {
		ToolOutcome {
			summary: crate::observer::clip(&message, 140),
			content: self.truncate(message),
			is_error: true,
			effect: Effect::None,
		}
	}

	pub(crate) fn truncate(&self, text: String) -> String {
		let total = text.chars().count();
		if total <= self.max_result_chars {
			return text;
		}
		let kept: String = text.chars().take(self.max_result_chars).collect();
		format!(
			"{kept}\n[truncated: the result had {total} characters; request less at once, e.g. \
			 filter list_devices/get_device_info with query/limit or read one clip at a time]"
		)
	}

	fn restrict_plugins(&self, name: &str, args: &mut Value) -> Result<(), String> {
		// MCP trims device IDs and resolves bare catalog IDs too. Require a recognized
		// built-in at each selector, including the nested instrument specification.
		let spec = match name {
			"create_track" | "update_track" => args.get("instrument").filter(|v| !v.is_null()),
			"insert_device" | "get_device_info" => Some(&*args),
			_ => None,
		};
		let touches_instrument =
			name == "set_output_routes" || (name == "update_track" && spec.is_some());
		let device = spec
			.map(|s| {
				s.get("device")
					.and_then(Value::as_str)
					.ok_or("missing 'device'")
			})
			.transpose()?;
		if let Some(id) = device
			.filter(|id| cadenza_mcp::convert::needs_catalog(id))
			.or_else(|| find_plugin_id(args))
		{
			return Err(format!(
				"third-party plugins are disabled for this session ('{id}'); use built-in \
				 devices from list_devices"
			));
		}
		match name {
			"list_devices" => args["source"] = Value::String("builtin".into()),
			"save_project" => args["capture_plugin_states"] = Value::Bool(false),
			_ => {}
		}
		// Offline renders instantiate the project's plugins. Ordinary edits on the
		// same song stay available unless they target a plugin instance directly.
		let shared = self.server.shared_session();
		let session = || shared.lock().unwrap_or_else(|e| e.into_inner());
		let is_plugin = |track, device| {
			cadenza_mcp::convert::is_plugin_device(session().document().project(), track, device)
		};
		let uses_plugin = match name {
			"render"
			| "export_stems"
			| "freeze_track"
			| "analyze_mix"
			| "analyze_track"
			| "print_mix"
			| "analyze_alignment"
			| "analyze_distortion"
			| "locate_peaks"
			| "review_production"
			| "compare_to_reference"
			| "match_eq" => cadenza_mcp::session::uses_plugins(session().document().project()),
			"list_presets" | "load_preset" | "save_preset" | "remove_device"
			| "set_device_params" | "set_bypass" | "set_sidechain" | "set_midi_input"
			| "set_modulators" => {
				let track = serde_json::from_value(args["track_id"].clone())
					.map_err(|_| "invalid 'track_id'")?;
				let device = serde_json::from_value(args["device_id"].clone())
					.map_err(|_| "invalid 'device_id'")?;
				is_plugin(track, device)
			}
			"set_param" | "set_automation" => {
				let address: cadenza_core::ParamAddress =
					serde_json::from_value(args["address"].clone())
						.map_err(|_| "invalid parameter address")?;
				matches!(address.target, cadenza_core::ParamTarget::Device { device, .. }
					if is_plugin(address.track, device))
			}
			_ if touches_instrument => {
				let track = serde_json::from_value(args["track_id"].clone())
					.map_err(|_| "invalid 'track_id'")?;
				session()
					.document()
					.project()
					.track(track)
					.and_then(|t| t.instrument.as_ref())
					.is_some_and(|d| d.is_plugin())
			}
			_ => false,
		};
		if uses_plugin {
			return Err(format!(
				"'{name}' would use a third-party device in this project; plugins are disabled for this session"
			));
		}
		Ok(())
	}

	fn apply_policy(&self, name: &str, mut args: Value) -> Result<Value, String> {
		if !offered(name, self.allow_plugins) || self.hidden.contains(&name) {
			return Err(format!(
				"tool '{name}' is not available in this session; use the tools you were given"
			));
		}
		if args.is_null() {
			args = Value::Object(Map::new());
		} else if !args.is_object() {
			return Err("tool arguments must be a JSON object".into());
		}
		if !self.allow_plugins {
			self.restrict_plugins(name, &mut args)?;
		}
		let obj = args.as_object_mut().expect("checked above");
		match name {
			"list_devices" => {
				obj.entry("compact").or_insert(Value::Bool(true));
			}
			"get_device_info" => {
				// Rack patches have hundreds of destinations. Preserve the preset
				// names and next_offset even on the first unfiltered lookup.
				if obj.get("limit").is_none_or(Value::is_null) {
					obj.insert("limit".into(), Value::from(32));
				}
			}
			"load_preset" if self.hidden.contains(&"list_presets") => {
				if obj
					.get("source")
					.is_some_and(|s| !s.is_null() && s != "factory")
				{
					return Err("Only factory presets are available in this session.".into());
				}
				obj.insert("source".into(), Value::String("factory".into()));
			}
			"save_project" => {
				let raw = obj.get("path").and_then(Value::as_str).unwrap_or(
					self.policy
						.default_project()
						.to_str()
						.ok_or("invalid project path")?,
				);
				let path = self.policy.resolve(raw, PROJECT_EXTENSION)?;
				obj.insert("path".into(), path_value(&path));
			}
			"open_project" => {
				let raw = obj
					.get("path")
					.and_then(Value::as_str)
					.ok_or("missing 'path'")?;
				let path = self.policy.resolve(raw, PROJECT_EXTENSION)?;
				obj.insert("path".into(), path_value(&path));
			}
			"render" => {
				let raw = obj.get("path").and_then(Value::as_str).unwrap_or(
					self.policy
						.default_wav()
						.to_str()
						.ok_or("invalid render path")?,
				);
				let path = self.policy.resolve_any(raw, RENDER_EXTENSIONS)?;
				// The engine sanitizes the stem and uses a lowercase extension. Check
				// the file it will actually open as well as the requested path.
				let stem = path
					.file_stem()
					.and_then(|s| s.to_str())
					.ok_or("invalid render name")?;
				let stem = cadenza_model::files::sanitize_file_name(stem);
				let ext = path
					.extension()
					.and_then(|e| e.to_str())
					.expect("validated extension");
				let output = path.with_file_name(format!("{stem}.{}", ext.to_ascii_lowercase()));
				if output.is_symlink() {
					return Err("render output is a symbolic link".into());
				}
				obj.insert("path".into(), path_value(&path));
			}
			"print_mix" => {
				// Explicit even on unsaved projects. Never fall back to a project path
				// that may differ from this isolated session's root.
				let raw = match obj.get("output_dir") {
					None | Some(Value::Null) => "Audio",
					Some(value) => value.as_str().ok_or("invalid output_dir")?,
				};
				let dir = self.policy.resolve_dir_create(raw)?;
				obj.insert("output_dir".into(), path_value(&dir));
			}
			"preview_codec" | "analyze_album" => {
				let resolve = |value: &mut Value| -> Result<(), String> {
					let raw = value.as_str().ok_or("expected an audio file path")?;
					let path = self.policy.resolve_read(raw, &["wav", "flac"])?;
					*value = path_value(&path);
					Ok(())
				};
				if name == "analyze_album" {
					let paths = obj
						.get_mut("paths")
						.and_then(Value::as_array_mut)
						.ok_or("missing album paths")?;
					for path in paths {
						resolve(path)?;
					}
				} else {
					resolve(obj.get_mut("path").ok_or("missing 'path'")?)?;
				}
				if let Some(raw) = obj.get("output_dir").and_then(Value::as_str) {
					let dir = self.policy.new_output_dir(raw)?;
					obj.insert("output_dir".into(), path_value(&dir));
				}
			}
			// Audio/MIDI files are read from and written to the session folder only.
			"import_audio" | "import_midi" | "export_midi" | "get_audio_info" => {
				let extensions = match name {
					"import_midi" | "export_midi" => MIDI_EXTENSIONS,
					_ => cadenza_mcp::tools::audio::AUDIO_EXTENSIONS,
				};
				match obj.get("path").and_then(Value::as_str) {
					Some(raw) => {
						let path = self.policy.resolve_any(raw, extensions)?;
						obj.insert("path".into(), path_value(&path));
					}
					None if name == "get_audio_info" => {}
					None => return Err("missing 'path'".into()),
				}
			}
			"audio_to_midi" => {
				if let Some(raw) = obj.get("mpe_path").and_then(Value::as_str) {
					let path = self.policy.resolve_any(raw, MIDI_EXTENSIONS)?;
					obj.insert("mpe_path".into(), path_value(&path));
				}
			}
			"compare_to_reference" => {
				let raw = obj
					.get("file")
					.and_then(Value::as_str)
					.ok_or("missing 'file'")?;
				let path = self
					.policy
					.resolve_read(raw, cadenza_mcp::tools::audio::AUDIO_EXTENSIONS)?;
				obj.insert("file".into(), path_value(&path));
			}
			"match_eq" => {
				if let Some(raw) = obj.get("reference_file").and_then(Value::as_str) {
					let path = self
						.policy
						.resolve_read(raw, cadenza_mcp::tools::audio::AUDIO_EXTENSIONS)?;
					obj.insert("reference_file".into(), path_value(&path));
				}
			}
			"relink_files" => {
				let raw = obj
					.get("search_folder")
					.and_then(Value::as_str)
					.ok_or("missing 'search_folder'")?;
				let path = self.policy.resolve_dir(raw)?;
				obj.insert("search_folder".into(), path_value(&path));
			}
			"export_stems" => {
				let raw = obj
					.get("folder")
					.and_then(Value::as_str)
					.unwrap_or("Renders")
					.to_owned();
				let path = self.policy.resolve_dir_create(&raw)?;
				obj.insert("folder".into(), path_value(&path));
			}
			"pack_project" => {
				let raw = obj
					.get("path")
					.and_then(Value::as_str)
					.ok_or("missing 'path'")?;
				let path = self.policy.resolve_any(raw, ARCHIVE_EXTENSIONS)?;
				obj.insert("path".into(), path_value(&path));
			}
			// Samples come from the session folder or the factory sample library.
			"load_sample" => {
				let raw = obj
					.get("path")
					.and_then(Value::as_str)
					.ok_or("missing 'path'")?;
				let path = self.policy.resolve_sample(raw)?;
				obj.insert("path".into(), path_value(&path));
			}
			"scan_plugins" => {
				let custom = obj
					.get("paths")
					.is_some_and(|p| p.as_array().is_some_and(|a| !a.is_empty()));
				if custom {
					return Err(
						"custom scan paths are disabled; omit 'paths' to scan the standard \
						 plugin locations"
							.into(),
					);
				}
			}
			_ => {}
		}
		Ok(args)
	}
}

fn offered(name: &str, allow_plugins: bool) -> bool {
	!HIDDEN_TOOLS.contains(&name) && (allow_plugins || !PLUGIN_TOOLS.contains(&name))
}

/// File-path tools get a note that paths are relative to the session folder.
fn describe(name: &str, description: String) -> String {
	match name {
		"list_devices" => {
			format!(
				"{description} Compact by default. Follow next_offset for more devices. Inspect descriptions and controls with get_device_info."
			)
		}
		"get_device_info" => {
			format!("{description} Default page size 32. Follow next_offset or narrow param_query.")
		}
		"save_project" | "open_project" | "render" | "import_audio" | "import_midi"
		| "export_midi" | "get_audio_info" | "relink_files" | "pack_project" | "export_stems"
		| "audio_to_midi" | "print_mix" | "analyze_album" | "preview_codec" => format!(
			"{description} Paths are file names relative to the session folder; locations \
			 outside it are rejected."
		),
		"load_sample" => format!(
			"{description} Paths are file names relative to the session folder, or factory \
			 sample paths from list_factory_samples; other locations are rejected."
		),
		_ => description,
	}
}

fn path_value(path: &Path) -> Value {
	Value::String(path.display().to_string())
}

/// Parses the model's argument text into a JSON object (empty text means no arguments).
fn parse_arguments(raw: &str) -> Result<Value, String> {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return Ok(Value::Object(Map::new()));
	}
	match serde_json::from_str::<Value>(trimmed) {
		Ok(Value::Object(map)) => Ok(Value::Object(map)),
		Ok(Value::Null) => Ok(Value::Object(Map::new())),
		Ok(other) => Err(format!(
			"tool arguments must be a JSON object, got {}; re-send the call with an object",
			crate::observer::clip(&other.to_string(), 120)
		)),
		Err(err) => Err(format!(
			"tool arguments are not valid JSON ({err}); nothing was executed. Received: {}. \
			 Re-send the call with a valid JSON object.",
			crate::observer::clip(trimmed, 200)
		)),
	}
}

fn find_plugin_id(value: &Value) -> Option<&str> {
	match value {
		Value::String(s)
			if s.trim_start().starts_with("clap:") || s.trim_start().starts_with("vst3:") =>
		{
			Some(s)
		}
		Value::Array(items) => items.iter().find_map(find_plugin_id),
		Value::Object(map) => map.values().find_map(find_plugin_id),
		_ => None,
	}
}

pub fn compact(value: &Value) -> String {
	match value {
		Value::String(s) => s.clone(),
		other => other.to_string(),
	}
}

/// Keep the producer's discovery response valid JSON as the catalog grows.
/// Keep requested preset descriptions. Device descriptions can be retrieved separately.
/// Shorten the page at an entry boundary and resume at the first entry left out.
fn catalog_page(value: &mut Value, budget: usize, presets: bool) -> Option<String> {
	let mut text = compact(value);
	if text.chars().count() <= budget {
		return Some(text);
	}
	let offset = value["offset"].as_u64()?;
	let field = if presets { "presets" } else { "devices" };
	if !presets {
		for device in value[field].as_array_mut()? {
			device.as_object_mut()?.remove("description");
		}
	}
	loop {
		text = compact(value);
		if text.chars().count() <= budget {
			return Some(text);
		}
		let entries = value[field].as_array_mut()?;
		if entries.len() <= 1 {
			return None;
		}
		let keep = entries.len() / 2;
		entries.truncate(keep);
		value["next_offset"] = Value::from(offset + keep as u64);
	}
}

/// "-14.2 LUFS, true peak -1.1 dBTP" from a render report or analyze_mix output.
fn loudness_summary(value: &Value) -> String {
	let report = value.get("report").unwrap_or(value);
	let master = &report["master"];
	match (
		master["lufs_integrated"].as_f64(),
		master["true_peak_db"].as_f64(),
	) {
		(Some(lufs), Some(tp)) => {
			let mut s = format!("{lufs:.1} LUFS, true peak {tp:.1} dBTP");
			if let Some(d) = report["duration_seconds"].as_f64() {
				s.push_str(&format!(", {d:.0} s"));
			}
			s
		}
		_ => crate::observer::clip(&compact(value), 140),
	}
}

/// Makes a schemars-generated schema portable across providers: drops `$schema`,
/// inlines `$ref`s into `$defs` (some providers reject references), and removes
/// non-standard numeric `format`s ("double", "uint32"...).
pub fn sanitize_schema(schema: Value) -> Value {
	let mut original = schema;
	if let Some(obj) = original.as_object_mut() {
		obj.remove("$schema");
	}
	let mut without_defs = original.clone();
	let defs = without_defs
		.as_object_mut()
		.and_then(|o| o.remove("$defs"))
		.unwrap_or(Value::Null);
	// a cyclic or unresolvable schema keeps its references
	inline_refs(without_defs, &defs, 0).unwrap_or(original)
}

fn inline_refs(value: Value, defs: &Value, depth: u32) -> Option<Value> {
	if depth > 32 {
		return None;
	}
	Some(match value {
		Value::Object(mut map) => {
			if let Some(Value::String(reference)) = map.get("$ref") {
				let name = reference.strip_prefix("#/$defs/")?;
				let mut target = defs.get(name)?.clone();
				map.remove("$ref");
				// sibling keywords (description, default) override the definition's
				if let Value::Object(target_map) = &mut target {
					for (k, v) in map {
						target_map.insert(k, v);
					}
				}
				return inline_refs(target, defs, depth + 1);
			}
			let mut out = Map::new();
			for (key, val) in map {
				if key == "format"
					&& matches!(&val, Value::String(f) if !STANDARD_FORMATS.contains(&f.as_str()))
				{
					continue;
				}
				out.insert(key, inline_refs(val, defs, depth + 1)?);
			}
			Value::Object(out)
		}
		Value::Array(items) => Value::Array(
			items
				.into_iter()
				.map(|v| inline_refs(v, defs, depth + 1))
				.collect::<Option<Vec<_>>>()?,
		),
		other => other,
	})
}

const STANDARD_FORMATS: &[&str] = &["uuid", "date-time", "date", "time", "email", "uri"];

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn policy() -> (PathPolicy, tempfile::TempDir) {
		let dir = tempfile::tempdir().unwrap();
		(
			PathPolicy::new(dir.path(), "song.cdz", "song.wav").unwrap(),
			dir,
		)
	}

	#[test]
	fn samples_load_from_the_session_folder_or_the_factory_library() {
		let (policy, dir) = policy();
		let factory = tempfile::tempdir().unwrap();
		let kick = factory.path().join("Kick.wav");
		std::fs::write(&kick, b"x").unwrap();
		let ok = policy
			.resolve_sample_in(kick.to_str().unwrap(), factory.path())
			.unwrap();
		assert_eq!(ok, real_path(kick).unwrap());
		let root = real_path(dir.path()).unwrap();
		assert_eq!(
			policy
				.resolve_sample_in("drums/snare.wav", factory.path())
				.unwrap(),
			root.join("drums/snare.wav")
		);
		let err = policy
			.resolve_sample_in("/etc/passwd.wav", factory.path())
			.unwrap_err();
		assert!(err.contains("factory samples"), "{err}");
		assert!(
			policy
				.resolve_sample_in("notes.txt", factory.path())
				.is_err()
		);
	}

	#[test]
	fn a_reference_track_outside_the_folder_is_readable_once_allowed() {
		let (mut policy, _dir) = policy();
		let outside = tempfile::tempdir().unwrap();
		let reference = outside.path().join("hit.wav");
		let other = outside.path().join("other.wav");
		std::fs::write(&reference, b"x").unwrap();
		std::fs::write(&other, b"x").unwrap();
		let exts = cadenza_mcp::tools::audio::AUDIO_EXTENSIONS;
		assert!(
			policy
				.resolve_read(reference.to_str().unwrap(), exts)
				.is_err()
		);
		policy.allow_read(&reference);
		assert_eq!(
			policy
				.resolve_read(reference.to_str().unwrap(), exts)
				.unwrap(),
			real_path(reference).unwrap()
		);
		assert!(policy.resolve_read(other.to_str().unwrap(), exts).is_err());
	}

	#[test]
	fn paths_are_confined_to_the_session_folder() {
		let (policy, dir) = policy();
		let root = real_path(dir.path()).unwrap();
		assert_eq!(
			policy.resolve("mix.wav", "wav").unwrap(),
			root.join("mix.wav")
		);
		assert_eq!(
			policy.resolve("takes/v2.wav", "wav").unwrap(),
			root.join("takes/v2.wav")
		);
		assert!(root.join("takes").is_dir());
		let inside = root.join("abs.wav");
		assert_eq!(
			policy.resolve(inside.to_str().unwrap(), "wav").unwrap(),
			inside
		);
		for bad in [
			"/etc/passwd.wav",
			"../escape.wav",
			"a/../../b.wav",
			"",
			"mix.mp3",
		] {
			assert!(policy.resolve(bad, "wav").is_err(), "{bad} accepted");
		}
	}

	#[cfg(unix)]
	#[test]
	fn symlinked_folders_cannot_escape() {
		let (policy, dir) = policy();
		let outside = tempfile::tempdir().unwrap();
		std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
		assert!(policy.resolve("link/x.wav", "wav").is_err());
		assert!(policy.resolve("link/new/track.wav", "wav").is_err());
		assert!(policy.resolve_dir_create("link/new/stems").is_err());
		assert!(!outside.path().join("new").exists());
	}

	#[cfg(unix)]
	#[test]
	fn an_allowed_reference_link_must_still_point_to_the_chosen_file() {
		let (mut policy, _dir) = policy();
		let outside = tempfile::tempdir().unwrap();
		let reference = outside.path().join("ref.wav");
		let link = outside.path().join("chosen.wav");
		let selected = link.to_str().unwrap();
		std::fs::write(&reference, b"ref").unwrap();
		std::os::unix::fs::symlink(&reference, &link).unwrap();
		policy.allow_read(&link);
		assert_eq!(
			policy.resolve_read(selected, &["wav"]).unwrap(),
			real_path(&reference).unwrap()
		);
		std::fs::remove_file(&link).unwrap();
		std::fs::write(&link, b"different").unwrap();
		assert!(policy.resolve_read(selected, &["wav"]).is_err());
	}

	#[cfg(unix)]
	#[test]
	fn default_and_sanitized_outputs_cannot_follow_links() {
		let (policy, _dir) = policy();
		let outside = tempfile::tempdir().unwrap();
		for path in [policy.default_project(), policy.default_wav()] {
			std::os::unix::fs::symlink(outside.path().join("target"), path).unwrap();
		}
		let bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 10_000);
		assert!(bridge.apply_policy("save_project", json!({})).is_err());
		assert!(bridge.apply_policy("render", json!({})).is_err());
		// The engine turns this into song.wav.
		assert!(
			bridge
				.apply_policy("render", json!({"path": ".song.WAV"}))
				.is_err()
		);
	}

	#[test]
	fn delivery_confines_all_inputs_and_leaves_output_creation_to_the_writer() {
		let (policy, dir) = policy();
		let root = real_path(dir.path()).unwrap();
		let bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 10_000);
		let album = bridge
			.apply_policy(
				"analyze_album",
				json!({
					"paths": ["one.wav", "two.flac"], "output_dir": "masters/album"
				}),
			)
			.unwrap();
		assert_eq!(
			album["paths"],
			json!([root.join("one.wav"), root.join("two.flac")])
		);
		let destination = root.join("masters").join("album");
		assert_eq!(album["output_dir"], json!(destination));
		assert!(!destination.exists());
		let preview = bridge
			.apply_policy("preview_codec", json!({"path":"one.wav"}))
			.unwrap();
		assert_eq!(preview["path"], json!(root.join("one.wav")));
		assert!(preview.get("output_dir").is_none());
		let print = bridge.apply_policy("print_mix", json!({})).unwrap();
		assert_eq!(print["output_dir"], json!(root.join("Audio")));
		for (tool, args) in [
			("analyze_album", json!({"paths":["one.wav","../two.flac"]})),
			("analyze_album", json!({"paths":["one.wav",null]})),
			("preview_codec", json!({"path":"one.mp3"})),
			(
				"preview_codec",
				json!({"path":"one.wav","output_dir":"masters"}),
			),
			(
				"preview_codec",
				json!({"path":"one.wav","output_dir":"../other"}),
			),
			("print_mix", json!({"output_dir":"../outside"})),
		] {
			assert!(bridge.apply_policy(tool, args).is_err(), "{tool}");
		}
	}

	#[cfg(unix)]
	#[test]
	fn generated_audio_paths_do_not_follow_links_outside_the_session() {
		let (policy, dir) = policy();
		let outside = tempfile::tempdir().unwrap();
		std::os::unix::fs::symlink(outside.path(), dir.path().join("Audio")).unwrap();
		let bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 10_000);
		for (tool, args) in [
			("print_mix", json!({})),
			(
				"preview_codec",
				json!({"path":"one.wav","output_dir":"Audio/new/codec"}),
			),
			(
				"analyze_album",
				json!({"paths":["one.wav","Audio/two.wav"]}),
			),
		] {
			assert!(bridge.apply_policy(tool, args).is_err(), "{tool}");
		}
		assert!(!outside.path().join("new").exists());
	}

	#[test]
	fn file_tools_are_confined_and_typed() {
		let (policy, dir) = policy();
		let root = real_path(dir.path()).unwrap();
		let bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 10_000);
		let ok = |name: &str, path: &str| {
			bridge
				.apply_policy(name, json!({ "path": path }))
				.map(|v| v["path"].as_str().unwrap().to_owned())
		};
		assert_eq!(
			ok("render", "mix.flac").unwrap(),
			root.join("mix.flac").display().to_string()
		);
		assert!(ok("render", "mix.aiff").is_err());
		assert!(ok("import_audio", "takes/vox.wav").is_ok());
		assert!(ok("import_audio", "/etc/passwd.wav").is_err());
		assert!(ok("import_audio", "song.mid").is_err());
		assert!(ok("import_midi", "song.mid").is_ok());
		assert!(ok("pack_project", "share/Song.cdzpack").is_ok());
		assert!(ok("pack_project", "/tmp/Song.cdzpack").is_err());
		let relink =
			|folder: &str| bridge.apply_policy("relink_files", json!({ "search_folder": folder }));
		std::fs::create_dir_all(root.join("takes")).unwrap();
		assert_eq!(
			relink("takes").unwrap()["search_folder"],
			json!(root.join("takes").display().to_string())
		);
		assert!(relink(".").is_ok());
		assert!(relink("/etc").is_err());
		assert!(relink("../").is_err());
		let stems = bridge.apply_policy("export_stems", json!({})).unwrap();
		assert_eq!(
			stems["folder"],
			json!(root.join("Renders").display().to_string())
		);
		assert!(
			bridge
				.apply_policy("export_stems", json!({ "folder": "/tmp" }))
				.is_err()
		);
		assert!(ok("export_midi", "../out.mid").is_err());
		assert!(ok("export_midi", "out.wav").unwrap_err().contains(".mid"));
		let mpe = |path: &str| bridge.apply_policy("audio_to_midi", json!({ "mpe_path": path }));
		assert_eq!(
			mpe("chords.mid").unwrap()["mpe_path"],
			json!(root.join("chords.mid").display().to_string())
		);
		assert!(mpe("/tmp/chords.mid").is_err());
		assert!(mpe("chords.wav").is_err());
		assert!(bridge.apply_policy("audio_to_midi", json!({})).is_ok());
		assert!(ok("get_audio_info", "/tmp/x.wav").is_err());
		assert!(bridge.apply_policy("get_audio_info", json!({})).is_ok());
		assert!(bridge.apply_policy("import_midi", json!({})).is_err());
		assert!(
			bridge
				.specs()
				.iter()
				.any(|s| s.name == "import_audio" && s.description.contains("session folder"))
		);
	}

	#[tokio::test]
	async fn device_discovery_keeps_complete_entries_and_resumes_without_gaps() {
		let (policy, _dir) = policy();
		let mut bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 16_000);
		let result = bridge.dispatch("list_devices", json!({})).await;
		assert!(!result.is_error && result.content.chars().count() <= 16_000);
		let full: Value = serde_json::from_str(&result.content).unwrap();
		let ids = |page: &Value| {
			page["devices"]
				.as_array()
				.unwrap()
				.iter()
				.map(|d| d["id"].as_str().unwrap().to_owned())
				.collect::<Vec<_>>()
		};
		let expected = ids(&full);
		assert_eq!(expected.len(), full["total"].as_u64().unwrap() as usize);
		for name in ["instrument_rack", "studio_room", "guitar_amp", "wah"] {
			assert!(expected.iter().any(|d| d == name), "{name}");
		}
		bridge.max_result_chars = 900;
		let mut seen = Vec::new();
		loop {
			let args = json!({"offset":seen.len(), "limit":12});
			let result = bridge.dispatch("list_devices", args).await;
			assert!(!result.is_error && result.content.chars().count() <= 900);
			let page: Value = serde_json::from_str(&result.content).unwrap();
			assert_eq!(page["offset"], seen.len());
			assert_eq!(page["total"], expected.len());
			let entries = ids(&page);
			assert!(!entries.is_empty());
			seen.extend(entries);
			assert!(seen.len() <= expected.len());
			if page.get("next_offset").is_none() {
				break;
			}
			assert_eq!(page["next_offset"], seen.len());
		}
		assert_eq!(seen, expected);
	}

	#[tokio::test]
	async fn synth_presets_fit_the_chat_budget_and_resume_without_gaps() {
		let (policy, _dir) = policy();
		let bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 16_000);
		let track = bridge
			.dispatch(
				"create_track",
				json!({
					"name":"EDM", "kind":"instrument", "instrument":{"device":"poly_synth"}
				}),
			)
			.await;
		assert!(!track.is_error, "{}", track.content);
		let ids: Value = serde_json::from_str(&track.content).unwrap();
		let mut seen = std::collections::BTreeSet::new();
		loop {
			let response = bridge
				.dispatch(
					"list_presets",
					json!({
						"track_id":ids["track_id"],"device_id":ids["instrument_device_id"],"offset":seen.len()
					}),
				)
				.await;
			assert!(!response.is_error, "{}", response.content);
			let page: Value = serde_json::from_str(&response.content).unwrap();
			assert_eq!(page["offset"], seen.len());
			for p in page["presets"].as_array().unwrap() {
				assert!(seen.insert(p["name"].as_str().unwrap().to_owned()));
			}
			if page.get("next_offset").is_none() {
				assert_eq!(page["total"], seen.len());
				break;
			}
			assert_eq!(page["next_offset"], seen.len());
		}
		assert!(seen.len() >= 250);
	}

	#[tokio::test]
	async fn reading_research_keeps_a_previous_save_and_render_current() {
		let (policy, _dir) = policy();
		let bridge = ToolBridge::new(CadenzaServer::new(), policy, false, 16_000);
		for (name, args) in [
			("knowledge_search", json!({"query":"melody motif"})),
			("knowledge_get", json!({"id":"T033"})),
		] {
			let outcome = bridge.dispatch(name, args).await;
			assert!(!outcome.is_error, "{}", outcome.content);
			assert_eq!(outcome.effect, Effect::None);
			assert!(serde_json::from_str::<Value>(&outcome.content).is_ok());
		}
	}

	#[test]
	fn session_bridges_hide_document_replacing_tools() {
		let (policy, _dir) = policy();
		let bridge = ToolBridge::with_hidden(
			CadenzaServer::new(),
			policy,
			false,
			10_000,
			SESSION_HIDDEN_TOOLS,
		);
		let names: Vec<&str> = bridge.specs().iter().map(|s| s.name.as_str()).collect();
		assert!(!names.contains(&"new_project") && !names.contains(&"open_project"));
		assert!(!names.contains(&"play"));
		assert!(names.contains(&"get_project") && names.contains(&"undo"));
		assert!(
			bridge
				.apply_policy("new_project", json!({"name": "x"}))
				.unwrap_err()
				.contains("not available")
		);
	}

	#[test]
	fn isolated_bridge_hides_unsafe_tools_and_refuses_direct_requests() {
		let (policy, _dir) = policy();
		let bridge = ToolBridge::with_hidden(
			CadenzaServer::new(),
			policy,
			false,
			10_000,
			ISOLATED_HIDDEN_TOOLS,
		);
		let offered = |name| bridge.specs().iter().any(|s| s.name == name);
		for &name in SESSION_HIDDEN_TOOLS
			.iter()
			.chain(PLUGIN_TOOLS)
			.chain(ISOLATED_HIDDEN_TOOLS)
		{
			assert!(!offered(name), "{name}");
			let err = bridge.apply_policy(name, json!({})).unwrap_err();
			assert!(err.contains("not available"), "{name}");
		}
		for name in [
			"get_project",
			"get_device_info",
			"create_track",
			"insert_device",
			"add_notes",
			"analyze_mix",
			"render",
			"export_midi",
		] {
			assert!(offered(name), "{name}");
		}
	}

	#[test]
	fn disabled_plugins_require_recognized_builtin_selectors() {
		let (policy, _dir) = policy();
		let bridge = ToolBridge::new(CadenzaServer::new(), policy.clone(), false, 10_000);
		let check = |name, args| bridge.apply_policy(name, args);
		for id in [
			"org.example.synth",
			"  clap:org.example.synth",
			"\tvst3:abc",
			"ABCDEF012345",
		] {
			for name in [
				"get_device_info",
				"insert_device",
				"create_track",
				"update_track",
			] {
				let spec = json!({"device": id});
				let args = if matches!(name, "create_track" | "update_track") {
					json!({"instrument": spec})
				} else {
					spec
				};
				let err = check(name, args).unwrap_err();
				assert!(err.contains("plugins are disabled"), "{name} {id}: {err}");
			}
		}
		let malformed = json!({"instrument":["org.example.synth", {}]});
		assert!(check("create_track", malformed).is_err());
		let synth = json!({"instrument":{"device":"poly_synth","preset":"Sub Bass"}});
		assert!(check("create_track", synth).is_ok());
		assert!(check("create_track", json!({"kind":"audio"})).is_ok());
		assert!(check("insert_device", json!({"device":" eq "})).is_ok());
		let list = check("list_devices", json!({"source":"all"})).unwrap();
		assert_eq!(list["source"], "builtin");
		let enabled = ToolBridge::new(CadenzaServer::new(), policy, true, 10_000);
		let plugin = json!({"device":"clap:org.example.fx"});
		assert!(enabled.apply_policy("insert_device", plugin).is_ok());
		let save = enabled.apply_policy("save_project", json!({})).unwrap();
		assert!(save.get("capture_plugin_states").is_none());
	}

	#[tokio::test]
	async fn disabled_plugins_check_the_live_document_and_skip_state_capture() {
		use cadenza_model::{Device, DeviceKind, Document, Project, Track, TrackKind};
		let (policy, dir) = policy();
		let session =
			cadenza_mcp::Session::with_plugin_cache(dir.path().join("cache")).into_shared();
		let isolated = ToolBridge::with_hidden(
			CadenzaServer::with_shared_session(session.clone()),
			policy.clone(),
			false,
			10_000,
			ISOLATED_HIDDEN_TOOLS,
		);
		let bridge = ToolBridge::new(
			CadenzaServer::with_shared_session(session.clone()),
			policy,
			false,
			10_000,
		);
		assert!(bridge.apply_policy("render", json!({})).is_ok());
		let mut project = Project::new("Live");
		let mut plugin = Device::builtin("eq", "Effect");
		plugin.kind = DeviceKind::Clap {
			plugin_id: "org.example.fx".into(),
			path: dir.path().join("fixture.clap"),
		};
		let id = plugin.id;
		project.master.inserts.push(plugin);
		let synth = Device::builtin("poly_synth", "Synth");
		let builtin = synth.id;
		let track = Track::new("Keys", TrackKind::Instrument).with_instrument(synth);
		let keys = track.id;
		project.tracks.push(track);
		let mut instrument = Device::builtin("poly_synth", "External");
		instrument.kind = DeviceKind::Vst3 {
			class_id: "fixture".into(),
			path: dir.path().join("fixture.vst3"),
		};
		let track = Track::new("External", TrackKind::Instrument).with_instrument(instrument);
		let external = track.id;
		project.tracks.push(track);
		session.lock().unwrap().reset(Document::new(project), None);
		let blocked = |name, args| {
			let err = bridge.apply_policy(name, args).unwrap_err();
			assert!(err.contains("plugins are disabled"), "{name}: {err}");
		};
		for name in [
			"render",
			"print_mix",
			"analyze_alignment",
			"analyze_distortion",
			"locate_peaks",
			"review_production",
			"analyze_mix",
			"analyze_track",
			"compare_to_reference",
			"match_eq",
			"export_stems",
			"freeze_track",
		] {
			blocked(name, json!({}));
		}
		for name in [
			"list_presets",
			"save_preset",
			"load_preset",
			"set_device_params",
			"set_modulators",
			"set_bypass",
		] {
			blocked(name, json!({"device_id": id}));
		}
		for name in ["set_param", "set_automation"] {
			blocked(name, json!({"address": format!("master/device/{id}/gain")}));
		}
		blocked(
			"set_output_routes",
			json!({"track_id":external,"routes":[]}),
		);
		blocked(
			"update_track",
			json!({"track_id":external,"instrument":{"device":"instrument_rack"}}),
		);
		for (name, args) in [
			("add_marker", json!({"name":"Intro","beat":0})),
			("set_channel", json!({"track_id":keys,"volume_db":-3.0})),
			(
				"add_midi_clip",
				json!({"track_id":keys,"start_beat":0,"length_beats":4}),
			),
			("set_param", json!({"address":"master/volume","value":-1.0})),
			(
				"set_bypass",
				json!({"track_id":keys,"device_id":builtin,"bypass":true}),
			),
		] {
			let result = isolated
				.call(&ToolCall {
					id: name.into(),
					name: name.into(),
					arguments: args.to_string(),
				})
				.await;
			assert!(!result.is_error, "{name}: {}", result.content);
		}
		assert!(bridge.apply_policy("get_project", json!({})).is_ok());
		for args in [json!({}), json!({"capture_plugin_states": true})] {
			assert_eq!(
				bridge.apply_policy("save_project", args).unwrap()["capture_plugin_states"],
				false
			);
		}
		let saved = bridge.dispatch("save_project", json!({})).await;
		assert!(!saved.is_error, "{}", saved.content);
		assert!(!saved.content.contains("captured_plugin_states"));
	}

	#[test]
	fn schemas_lose_refs_and_nonstandard_formats() {
		let schema = json!({
			"$schema": "https://json-schema.org/draft/2020-12/schema",
			"$defs": {
				"Pitch": {"anyOf": [{"type": "string"}, {"type": "integer"}], "description": "note"},
				"Note": {"type": "object", "properties": {"pitch": {"$ref": "#/$defs/Pitch"},
					"start": {"type": "number", "format": "double"}}}
			},
			"type": "object",
			"properties": {
				"clip_id": {"type": "string", "format": "uuid"},
				"notes": {"type": "array", "items": {"$ref": "#/$defs/Note"}},
				"first": {"$ref": "#/$defs/Pitch", "description": "override"}
			}
		});
		let clean = sanitize_schema(schema);
		let text = clean.to_string();
		assert!(!text.contains("$ref") && !text.contains("$defs") && !text.contains("$schema"));
		assert!(!text.contains("double"));
		assert_eq!(clean["properties"]["clip_id"]["format"], "uuid");
		assert_eq!(
			clean["properties"]["notes"]["items"]["properties"]["pitch"]["anyOf"][0]["type"],
			"string"
		);
		assert_eq!(clean["properties"]["first"]["description"], "override");
	}

	#[test]
	fn arguments_parse_robustly() {
		assert_eq!(parse_arguments("").unwrap(), json!({}));
		assert_eq!(parse_arguments("null").unwrap(), json!({}));
		assert_eq!(parse_arguments(" {\"a\":1} ").unwrap(), json!({"a": 1}));
		assert!(parse_arguments("[1]").unwrap_err().contains("object"));
		assert!(
			parse_arguments("{\"a\":")
				.unwrap_err()
				.contains("not valid JSON")
		);
	}

	#[test]
	fn plugin_ids_are_found_anywhere_in_arguments() {
		assert_eq!(
			find_plugin_id(&json!({"instrument": {"device": "clap:org.surge"}})),
			Some("clap:org.surge")
		);
		assert_eq!(find_plugin_id(&json!({"device": "poly_synth"})), None);
	}
}
