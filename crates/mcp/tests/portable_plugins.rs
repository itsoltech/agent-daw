//! Relink with synthetic catalog entries, then check audio parity with real test plugins.

mod plugin_support;

use std::{fs, path::Path, sync::Arc};

use cadenza_core::{ParamAddress, Tick};
use cadenza_engine::{PluginHosting, capture_state};
use cadenza_mcp::Session;
use cadenza_mcp::convert::{device_ref_for, plugin_ref_of, resolve_device};
use cadenza_mcp::tools::portable::*;
use cadenza_model::{
	AutomationLane, AutomationPoint, Device, DeviceKind, Document, OutputRoute, Project,
	SidechainSource, Track, TrackKind,
};
use cadenza_plugin_host::{
	AuxOutput, FileStamp, PluginCatalog, PluginDescriptor, PluginParam, PluginRole, encode_state,
};
use serde_json::json;

const SYNTH: &str = "org.example.Lead";
const FX: &str = "0123456789ABCDEF1234567890ABCDEF";

fn install(root: &Path, file: &str, id: &str, role: PluginRole) -> PluginDescriptor {
	let path = root.join(file);
	fs::write(&path, b"simulated plugin").unwrap();
	PluginDescriptor {
		format: cadenza_plugin_host::discovery::plugin_format(&path).unwrap(),
		path,
		id: id.into(),
		name: "Local name".into(),
		vendor: "Example".into(),
		version: "2.0".into(),
		role,
		features: vec![],
		description: String::new(),
		params: vec![PluginParam {
			id: "7".into(),
			name: "Tone".into(),
			module: String::new(),
			min: 0.0,
			max: 1.0,
			default: 0.5,
			stepped: false,
			automatable: true,
			bypass: false,
		}],
		audio_inputs: 2,
		audio_outputs: 2,
		note_input: true,
		latency_samples: 0,
		sidechain_channels: 2,
		aux_outputs: vec![AuxOutput {
			name: "Aux".into(),
			channels: 2,
		}],
	}
}

fn catalog(root: &Path, installed: &[&PluginDescriptor]) -> PluginCatalog {
	let path = root.join("plugins.json");
	let mut files = serde_json::Map::new();
	for desc in installed {
		files.insert(
			desc.path.to_str().unwrap().into(),
			json!({
				"stamp": FileStamp::of(&desc.path).unwrap(),
				"plugins": [desc]
			}),
		);
	}
	fs::write(
		&path,
		json!({"version": PluginCatalog::CACHE_VERSION, "files": files, "blocked": {}}).to_string(),
	)
	.unwrap();
	let catalog = PluginCatalog::load_or_default(path);
	assert_eq!(catalog.descriptors().count(), installed.len());
	catalog
}

fn effect(path: &str) -> Device {
	let mut device = Device::builtin("", "Saved FX name");
	device.kind = DeviceKind::Vst3 {
		class_id: FX.into(),
		path: path.into(),
	};
	device.params.insert("7".into(), 0.4);
	device.state = Some(encode_state(b"CDZV3\x01\x01\0\0\0X\0\0\0\0"));
	device
}

fn lane(track: Option<cadenza_core::TrackId>, device: &Device) -> AutomationLane {
	AutomationLane::new(
		ParamAddress::device(track, device.id, "7"),
		vec![
			AutomationPoint::new(Tick::ZERO, 0.25),
			AutomationPoint::new(Tick(960), 0.8),
		],
	)
}

#[test]
fn relinked_clap_instrument_and_master_render_identical_audio_after_reopen() {
	use cadenza_engine::{RenderOptions, render_offline};
	use cadenza_model::{Clip, Note};
	use plugin_support::{GAIN_ID, SINE_ID};

	let catalog = plugin_support::catalog();
	let plugin = |id: &str| Device {
		kind: DeviceKind::Clap {
			plugin_id: id.into(),
			path: catalog.find(id).unwrap().path.clone(),
		},
		..Device::builtin("", id)
	};
	let mut project = Project::new("CLAP");
	let mut track = Track::new("Keys", TrackKind::Instrument)
		.with_instrument(plugin(SINE_ID).with_param("0", -9.0));
	track.clips.push(
		Clip::midi("A", Tick::ZERO, Tick(960)).with_notes([Note::new(
			69,
			Tick::ZERO,
			Tick(720),
			0.8,
		)]),
	);
	project.tracks.push(track);
	let mut gain = plugin(GAIN_ID);
	let opts = RenderOptions {
		end: Some(Tick(960)),
		plugins: Some(catalog.clone()),
		hosting: PluginHosting::in_process(),
		..Default::default()
	};
	gain.state = capture_state(
		&gain.clone().with_param("0", -12.0),
		Some(&catalog),
		&opts.hosting,
	)
	.unwrap();
	assert!(gain.state.is_some());
	project.master.inserts.push(gain);
	let expected = render_offline(&project, &opts).unwrap();
	assert!(expected.left.iter().any(|sample| sample.abs() > 0.01));

	let expected_project = project.clone();
	for device in [
		project.tracks[0].instrument.as_mut().unwrap(),
		&mut project.master.inserts[0],
	] {
		let DeviceKind::Clap { path, .. } = &mut device.kind else {
			unreachable!()
		};
		*path = r"C:\OtherMachine\Plug-ins\Test.clap".into();
	}
	// Audition can use a unique local copy. State capture on save must wait for opt-in.
	assert_eq!(render_offline(&project, &opts).unwrap(), expected);
	let err = capture_state(&project.master.inserts[0], Some(&catalog), &opts.hosting).unwrap_err();
	assert!(err.to_string().contains("relink_plugins"), "{err}");
	let mut doc = Document::new(project);
	let report = relink_document_plugins(&mut doc, &catalog, false).unwrap();
	assert_eq!(report.relinked.len(), 2, "{report:?}");
	let temp = tempfile::tempdir().unwrap();
	let file = temp.path().join("Transfer.cdz");
	doc.project().save_json(&file).unwrap();
	let saved = Project::load_json(file).unwrap();
	assert_eq!(saved, expected_project);
	assert_eq!(render_offline(&saved, &opts).unwrap(), expected);
}

#[test]
fn windows_and_macos_paths_relink_without_changing_the_project_mix_or_state() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let synth = install(root, "synth.clap", SYNTH, PluginRole::Instrument);
	let fx = install(root, "plugin.vst3", FX, PluginRole::Effect);
	let catalog = catalog(root, &[&synth, &fx]);
	let mut project = Project::new("Tour");
	let mut lead = Device::builtin("", "Lead preset");
	lead.kind = DeviceKind::Clap {
		plugin_id: SYNTH.into(),
		path: r"C:\Program Files\Common Files\CLAP\Lead.clap".into(),
	};
	lead.params.insert("7".into(), 0.25);
	lead.state = Some(encode_state(b"opaque\0state"));
	lead.aux_outputs.push(OutputRoute { port: 1, bus: None });
	let mut track = Track::new("Lead", TrackKind::Instrument).with_instrument(lead);
	let key = Track::new("Key", TrackKind::Audio);
	let mut insert = effect("/Library/Audio/Plug-Ins/VST3/Old.vst3");
	insert.bypass = true;
	insert.sidechain = Some(SidechainSource {
		track: key.id,
		pre_fader: true,
	});
	insert.midi_input = Some(track.id);
	let master = effect(r"D:\VST3\Old.vst3");
	project.automation.push(lane(None, &master));
	project.automation.push(lane(Some(track.id), &insert));
	track.channel.inserts = vec![
		Device::builtin("gain", "Trim"),
		insert,
		Device::builtin("gain", "Output"),
	];
	project.tracks = vec![track, key];
	project.master.inserts.push(master);
	project.validate().unwrap();

	let mut session = Session::new();
	session.reset(Document::new(project.clone()), None);
	session.set_plugins(Arc::new(catalog));
	let preview = relink_plugins(&mut session, Default::default()).unwrap();
	assert!(preview.dry_run);
	assert_eq!(preview, plan_plugin_relinks(&project, &session.plugins()));
	assert_eq!(preview.relinked.len(), 3, "{preview:?}");
	assert_eq!(preview.relinked[0].plugin_id, format!("clap:{SYNTH}"));
	assert_eq!(preview.relinked[1].plugin_id, format!("vst3:{FX}"));
	assert!(preview.relinked.iter().all(|d| d.has_state));
	assert!(preview.unresolved.is_empty());
	assert!(session.is_clean());
	assert!(!session.document().can_undo());

	let apply = || RelinkPluginsArgs {
		dry_run: Some(false),
	};
	let report = relink_plugins(&mut session, apply()).unwrap();
	assert!(!report.dry_run);
	assert_eq!(report.relinked, preview.relinked);
	let mut expected = project.clone();
	expected.tracks[0].instrument.as_mut().unwrap().kind = DeviceKind::Clap {
		plugin_id: SYNTH.into(),
		path: synth.path.clone(),
	};
	let local = DeviceKind::Vst3 {
		class_id: FX.into(),
		path: fx.path.clone(),
	};
	expected.tracks[0].channel.inserts[1].kind = local.clone();
	expected.master.inserts[0].kind = local;
	assert_eq!(session.document().project(), &expected);
	assert!(!session.is_clean());
	let again = relink_plugins(&mut session, apply()).unwrap();
	assert_eq!(again.already_linked, 3);
	assert!(again.relinked.is_empty());
	assert_eq!(session.document().history_labels(), [RELINK_PLUGINS_LABEL]);
	assert_eq!(session.document_mut().undo().unwrap(), RELINK_PLUGINS_LABEL);
	assert_eq!(session.document().project(), &project);
	session.document_mut().redo().unwrap();
	assert_eq!(session.document().project(), &expected);
	let saved = root.join("Tour.cdz");
	session.document().project().save_json(&saved).unwrap();
	assert_eq!(Project::load_json(saved).unwrap(), expected);
}

#[test]
fn exact_file_beats_duplicates_ambiguous_and_cross_format_substitutions_are_refused() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let a = install(root, "a.vst3", FX, PluginRole::Effect);
	let b = install(root, "b.vst3", FX, PluginRole::Effect);
	let other_format = install(root, "a.clap", FX, PluginRole::Effect);
	let other_id = install(
		root,
		"old.vst3",
		&FX.to_ascii_lowercase(),
		PluginRole::Effect,
	);
	let mut p = Project::new("Duplicate");
	let missing = effect(r"Z:\Missing\old.vst3");
	p.master.inserts = vec![missing.clone(), effect(b.path.to_str().unwrap())];
	let wrong = catalog(root, &[&other_format, &other_id]);
	let mismatch = plan_plugin_relinks(&p, &wrong);
	assert_eq!(mismatch.unresolved.len(), 2);
	assert!(mismatch.relinked.is_empty());
	let cat = catalog(root, &[&a, &b, &other_format, &other_id]);
	assert_eq!(plugin_ref_of(&p.master.inserts[1], &cat), Some(&b));
	assert!(plugin_ref_of(&missing, &cat).is_none());
	assert!(cat.find_at(FX, Path::new("missing.vst3")).is_none());
	assert!(device_ref_for(&p, None, missing.id, Some(&cat)).is_none());
	assert!(
		resolve_device(
			&format!("vst3:{FX}"),
			cadenza_dsp::DeviceRole::Effect,
			Some(&cat)
		)
		.is_err()
	);
	let err = capture_state(&missing, Some(&cat), &PluginHosting::in_process()).unwrap_err();
	assert!(err.to_string().contains("scan_plugins"), "{err}");
	let mut doc = Document::new(p.clone());
	let report = relink_document_plugins(&mut doc, &cat, false).unwrap();
	assert_eq!(report.already_linked, 1);
	assert_eq!(report.unresolved.len(), 1);
	assert!(report.summary().contains("Multiple installed copies"));
	assert_eq!(
		report.unresolved[0].candidates,
		[a.path.display().to_string(), b.path.display().to_string()]
	);
	assert_eq!(doc.project(), &p);
	assert!(!doc.can_undo());

	// The catalog still contains both descriptors. Only one file remains on disk.
	fs::remove_file(&a.path).unwrap();
	let report = relink_document_plugins(&mut doc, &cat, false).unwrap();
	assert_eq!(report.relinked.len(), 1);
	assert_eq!(report.relinked[0].to, b.path.display().to_string());
	assert_eq!(report.already_linked, 1);
	fs::write(&b.path, b"changed after scanning").unwrap();
	let report = plan_plugin_relinks(doc.project(), &cat);
	assert!(
		report
			.unresolved
			.iter()
			.all(|p| p.reason.contains("scan_plugins"))
	);
	assert_eq!(report.unresolved.len(), 2);
}

#[test]
fn incompatible_parameters_automation_role_routing_and_state_are_reported_unchanged() {
	let temp = tempfile::tempdir().unwrap();
	let root = temp.path();
	let mut desc = install(root, "fx.vst3", FX, PluginRole::Effect);
	desc.sidechain_channels = 0;
	let cat = catalog(root, &[&desc]);
	let mut p = Project::new("Missing");
	let key = Track::new("Key", TrackKind::Audio);
	let fx = || effect("/usr/lib/vst3/old.vst3");
	let mut params = fx();
	params.params.insert("Tone".into(), 0.4); // no name fallback for persisted IDs
	let mut range = fx();
	range.params.insert("7".into(), 1.5);
	let mut state = fx();
	state.state = Some("!bad!".into());
	let mut header = fx();
	header.state = Some(encode_state(b"not VST3 state"));
	let automated = fx();
	let mut automation = lane(None, &automated);
	automation.points[0].value = -0.5;
	p.automation.push(automation);
	let mut sidechain = fx();
	sidechain.sidechain = Some(SidechainSource {
		track: key.id,
		pre_fader: false,
	});
	let present = root.join("not_scanned.vst3");
	fs::write(&present, b"other binary").unwrap();
	p.master.inserts = vec![
		params,
		range,
		state,
		header,
		automated,
		sidechain,
		effect(present.to_str().unwrap()),
		fx(),
	];
	p.tracks
		.push(Track::new("Wrong role", TrackKind::Instrument).with_instrument(fx()));
	p.tracks.push(key);
	p.validate().unwrap();
	let mut doc = Document::new(p.clone());
	let report = relink_document_plugins(&mut doc, &cat, false).unwrap();
	assert_eq!(report.relinked.len(), 1, "{report:?}");
	assert_eq!(report.unresolved.len(), 8);
	for message in [
		"role",
		"Tone",
		"1.5",
		"base64",
		"VST3 state",
		"Automation",
		"sidechain",
		"saved file exists",
	] {
		assert!(
			report.unresolved.iter().any(|d| d.reason.contains(message)),
			"{report:?}"
		);
	}
	assert_eq!(doc.project().master.inserts[..7], p.master.inserts[..7]);
	assert_eq!(doc.project().tracks, p.tracks);
	doc.undo().unwrap();
	assert_eq!(doc.project(), &p);
}
