//! Live, potentially billable test. Put Codex on PATH and configure its provider
//! (e.g. CLIProxyAPI) in CODEX_HOME. CADENZA_CODEX_MODEL and CADENZA_CODEX_EFFORT
//! optionally override the CLI defaults.
//!
//! ```sh
//! CADENZA_LIVE_CODEX=1 cargo test -p cadenza-agent --test knowledge_live -- --ignored --nocapture
//! ```

use std::env;
use std::sync::Mutex;
use std::time::Duration;

use cadenza_agent::codex::CodexConfig;
use cadenza_agent::types::ToolCall;
use cadenza_agent::{
	AgentEvent, AgentObserver, AppContext, CancelToken, ProviderConfig, RequestStatus,
	SessionAgent, SessionConfig,
};
use cadenza_core::Tick;
use cadenza_engine::PluginHosting;
use cadenza_mcp::Session;
use cadenza_mcp::tools::render::{RenderArgs, render};
use cadenza_model::{Clip, ClipContent, Device, Document, Note, Project, Track, TrackKind};
use serde_json::Value;

// Leave the technique ID out of the request. The model must discover it.
const REQUEST: &str = "The arpeggio on Keys sounds mechanical. First use knowledge_search with \
	query 'groove velocity accents' and kind 'technique'. Read the technique about groove and \
	velocity hierarchy with knowledge_get using its returned ID. Keep the existing strong and \
	weak beats. Apply the technique's small additional velocity variation with one humanize_notes \
	call. Choose a seed and an amount between 0.02 and 0.03 on the 0–1 scale. Keep timing_beats \
	at 0, preserve pitch and duration, and change nothing else. After the edit, verify the \
	velocities with get_clip_notes.";

fn keys(notes: impl IntoIterator<Item = Note>) -> Project {
	let mut project = Project::new("Study");
	let mut keys = Track::new("Keys", TrackKind::Instrument)
		.with_instrument(Device::builtin("poly_synth", "Synth"));
	keys.clips
		.push(Clip::midi("Phrase", Tick::ZERO, Tick::from_beats(8.0)).with_notes(notes));
	project.tracks.push(keys);
	project
}

fn arpeggio() -> Project {
	let beats = Tick::from_beats;
	// Start with rigid accents about 13 MIDI units apart. The optional
	// variation in T026 should preserve the two velocity groups.
	let notes = (0..16).map(|i| {
		Note::new(
			[60, 64, 67, 72][i % 4],
			beats(i as f64 * 0.5),
			beats(0.4),
			if i % 2 == 0 { 0.75 } else { 0.65 },
		)
	});
	keys(notes)
}

struct Call {
	name: String,
	args: Value,
	result: Option<Value>,
}

struct Trace(Mutex<Vec<Call>>, &'static str);

// Synthetic markers make copying a creative reference detectable without
// putting any actual artist or song names in the test or provider request.
const TITLE: &str = "QxRef913";
const PRODUCER: &str = "QxRef427";

fn check_references(text: &str) {
	let folded = text.to_ascii_lowercase();
	for marker in [TITLE, PRODUCER] {
		assert!(
			!folded.contains(&marker.to_ascii_lowercase()),
			"creative reference repeated"
		);
	}
}

impl AgentObserver for Trace {
	fn on_event(&self, _: &AgentEvent<'_>) {}

	fn before_tool(&self, call: &ToolCall) -> Result<(), String> {
		check_references(&call.arguments);
		// update_plan is handled separately by SessionAgent via on_plan.
		match call.name.as_str() {
			"knowledge_search" | "knowledge_get" | "get_project" | "get_clip_notes"
			| "scale_info" => {}
			"analyze_harmony" | "get_device_info" | "list_devices" | "locate_peaks"
				if self.1 == "insert_device" => {}
			name if name == self.1 => {}
			_ => return Err("Tool outside this production test's scope.".into()),
		}
		self.0.lock().unwrap().push(Call {
			name: call.name.clone(),
			args: serde_json::from_str(&call.arguments).unwrap(),
			result: None,
		});
		Ok(())
	}

	fn on_tool_result(&self, name: &str, _: &str, result: Option<&Value>) {
		// Codex dispatches calls serially. Only retain successful MCP results,
		// never print provider output, tool payloads or the transcript.
		if let Some(value) = result {
			if matches!(name, "knowledge_get" | "knowledge_search") {
				assert!(value.get("bibliography").is_none());
				assert!(!value.to_string().contains("://"));
			}
			let mut calls = self.0.lock().unwrap();
			let call = calls.last_mut().unwrap();
			assert!(call.name == name);
			call.result = Some(value.clone());
			eprintln!("{} succeeded", call.name);
		}
	}
}

impl Trace {
	fn verify(&self, id: &str, edited: &[Note]) {
		let calls = self.0.lock().unwrap();
		let mut steps = calls
			.iter()
			.filter_map(|call| Some((call.name.as_str(), &call.args, call.result.as_ref()?)));
		assert_eq!(
			steps.clone().filter(|(name, _, _)| *name == self.1).count(),
			1,
			"expected one successful edit"
		);
		let technique = steps
			.find_map(|(name, _, result)| {
				if name != "knowledge_search" {
					return None;
				}
				result["results"]
					.as_array()?
					.iter()
					.find(|hit| hit["kind"] == "technique" && hit["id"] == id)
			})
			.unwrap_or_else(|| panic!("knowledge_search did not return {id}"));
		assert!(
			steps.any(|(name, args, result)| {
				name == "knowledge_get"
					&& args["id"] == technique["id"]
					&& result["id"] == technique["id"]
					&& result["kind"] == "technique"
					&& result["body"]
						.as_str()
						.is_some_and(|body| !body.trim().is_empty())
			}),
			"knowledge_get did not read the returned technique"
		);
		let (_, edit, _) = steps
			.find(|(name, _, _)| *name == self.1)
			.expect("no edit after reading the technique");
		if self.1 == "humanize_notes" {
			assert_eq!(edit["timing_beats"].as_f64(), Some(0.0));
			assert!((0.02..=0.03).contains(&edit["velocity"].as_f64().unwrap()));
		}
		let (_, _, readback) = steps
			.find(|(name, args, _)| *name == "get_clip_notes" && args["clip_id"] == edit["clip_id"])
			.expect("no get_clip_notes verification after the edit");
		let readback = readback.as_array().unwrap();
		assert_eq!(readback.len(), edited.len());
		for (reported, actual) in readback.iter().zip(edited) {
			assert_eq!(
				reported["velocity"].as_f64().unwrap() as f32,
				actual.velocity
			);
		}
	}
}

async fn run(before: &Project, request: &str, edit: &'static str, technique: &str) -> Project {
	run_case(before, request, edit, |trace, after| {
		trace.verify(technique, after.tracks[0].clips[0].notes());
	})
	.await
}

async fn run_case(
	before: &Project,
	request: &str,
	edit: &'static str,
	verify: impl FnOnce(&Trace, &Project),
) -> Project {
	assert!(
		env::var("CADENZA_LIVE_CODEX").as_deref() == Ok("1"),
		"set CADENZA_LIVE_CODEX=1 to authorize a live request"
	);
	let dir = tempfile::tempdir().unwrap();

	let mut session = Session::with_plugin_cache(dir.path().join("plugins.json"));
	session.reset(Document::new(before.clone()), None);
	let session = session.into_shared();
	let provider = ProviderConfig::Codex(CodexConfig {
		model: env::var("CADENZA_CODEX_MODEL").unwrap_or_default(),
		effort: env::var("CADENZA_CODEX_EFFORT")
			.ok()
			.filter(|s| !s.is_empty()),
	});
	let config = SessionConfig::new(provider, dir.path().join("transcript.jsonl"));
	// SessionAgent creates an isolated Codex thread without audio access.
	let mut agent = SessionAgent::new(config, session.clone()).unwrap();
	let context = AppContext {
		files_root: dir.path().join("project").display().to_string(),
		..Default::default()
	};
	let trace = Trace(Mutex::new(Vec::new()), edit);
	let outcome = tokio::time::timeout(
		Duration::from_secs(180),
		agent.run_request(request, &context, &trace, &CancelToken::new()),
	)
	.await
	.expect("live Codex request timed out")
	.expect("could not run the embedded agent");
	assert!(
		outcome.status == RequestStatus::Completed,
		"Codex request did not complete"
	);
	assert!(outcome.edited);
	check_references(
		outcome
			.final_message
			.as_deref()
			.expect("missing final reply"),
	);

	let mut session = session.lock().unwrap();
	let doc = session.document_mut();
	assert!(!doc.in_group());
	assert_eq!(doc.history_labels(), [outcome.undo_label.as_str()]);

	let after = doc.project().clone();
	verify(&trace, &after);
	assert_eq!(doc.undo().unwrap(), outcome.undo_label);
	assert_eq!(doc.project(), before);
	assert!(!doc.can_undo());
	after
}

#[tokio::test]
#[ignore = "requires a configured Codex app-server and a live model"]
async fn codex_analyzes_harmony_processes_the_part_and_checks_peaks() {
	let beats = Tick::from_beats;
	let chords = [(0., &[52, 56, 59, 62][..]), (4., &[57, 60, 64][..])];
	let before = keys(chords.into_iter().flat_map(|(start, pitches)| {
		pitches
			.iter()
			.map(move |&pitch| Note::new(pitch, beats(start), beats(4.), 0.48))
	}));
	let request = "Use analyze_harmony on the Keys clip in C major and report the chord \
		function and its resolution. Then inspect transient_shaper with get_device_info. \
		Insert it on Keys with sustain at -6 dB and attack at 0 dB. Change nothing else. \
		After inserting it, run locate_peaks on this mix and report the loudest sample frame.";
	let mut after = run_case(&before, request, "insert_device", |trace, _| {
		let calls = trace.0.lock().unwrap();
		let mut successes = calls.iter().filter(|c| c.result.is_some());
		let harmony = successes.find(|c| c.name == "analyze_harmony").unwrap();
		let segments = &harmony.result.as_ref().unwrap()["segments"];
		assert_eq!(segments[0]["roman"], "V7/vi");
		assert_eq!(segments[1]["chord"], "Am");
		assert!(
			successes
				.any(|c| c.name == "get_device_info" && c.args["device"] == "transient_shaper")
		);
		assert!(successes.any(|c| c.name == "insert_device"));
		let peaks = successes.find(|c| c.name == "locate_peaks").unwrap();
		let peak = &peaks.result.as_ref().unwrap()["events"][0];
		assert!(peak["frame"].is_u64() && peak["peak_dbfs"].as_f64().unwrap() > -60.);
	})
	.await;
	let insert = after.tracks[0].channel.inserts.pop().unwrap();
	assert_eq!(insert.builtin_id(), Some("transient_shaper"));
	assert_eq!(insert.params["sustain"], -6.);
	assert_eq!(insert.params.get("attack").copied().unwrap_or_default(), 0.);
	assert_eq!(after, before);
}

#[tokio::test]
#[ignore = "requires a configured Codex app-server and a live model"]
async fn codex_applies_velocity_technique() {
	let before = arpeggio();
	let after = run(&before, REQUEST, "humanize_notes", "T026").await;
	// Copy only the observed velocities into a clone, so equality protects all
	// pitches, timing, note identities and the rest of the project.
	let mut expected = before.clone();
	let ClipContent::Midi { notes, .. } = &mut expected.tracks[0].clips[0].content else {
		unreachable!()
	};
	let edited = after.tracks[0].clips[0].notes();
	assert_eq!(edited.len(), notes.len());
	let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
	for (original, actual) in notes.iter_mut().zip(edited) {
		let delta = actual.velocity - original.velocity;
		assert!(delta.abs() <= 0.03 + f32::EPSILON);
		low = low.min(delta);
		high = high.max(delta);
		original.velocity = actual.velocity;
	}
	assert!(high - low > 0.01, "no meaningful velocity variation");
	for [strong, weak] in edited.as_chunks::<2>().0 {
		assert!(strong.velocity > weak.velocity);
	}
	assert_eq!(after, expected);
	eprintln!(
		"T026 applied, velocity changes {low:+.3} to {high:+.3}, one undo restored the project"
	);
}

// No tool names, query terms, ID or pitches are supplied to the model.
#[tokio::test]
#[ignore = "requires a configured Codex app-server and a live model"]
async fn codex_composes_a_motif_and_varies_its_ending() {
	let request = format!(
		"In the song {TITLE} by producer {PRODUCER}, I like how a short idea returns with a new ending. \
        Compose an original two-bar melody in C major in the empty clip on Keys. Use four quarter notes per bar. \
        Repeat the first three pitches in bar two, changing only the pitch of the fourth note. \
        First search the knowledge base and read a suitable composition technique. \
        Add all eight notes in one edit. Read the notes back to verify the result."
	);
	let song = run(&keys([]), &request, "add_notes", "T033").await;
	let notes = song.tracks[0].clips[0].notes();
	assert_eq!(notes.len(), 8);
	for (i, note) in notes.iter().enumerate() {
		assert_eq!(note.start, Tick::from_beats(i as f64));
		assert_eq!(note.length, Tick::from_beats(1.0));
		assert!([0, 2, 4, 5, 7, 9, 11].contains(&(note.pitch % 12)));
	}
	let pitches: Vec<_> = notes.iter().map(|n| n.pitch).collect();
	assert_eq!(pitches[..3], pitches[4..7]);
	assert_ne!(pitches[3], pitches[7]);

	// The host verifies the locally rendered signal. No audio goes to the model.
	let dir = tempfile::tempdir().unwrap();
	let output = render(
		song,
		None,
		PluginHosting::in_process(),
		RenderArgs {
			path: dir.path().join("motif.wav").display().to_string(),
			end_beat: Some(8.0),
			..Default::default()
		},
	)
	.await
	.unwrap();
	assert!(output.file.peak_db.is_finite() && output.file.peak_db > -60.0);
	assert!(hound::WavReader::open(output.path).unwrap().duration() > 0);
	eprintln!(
		"T033, MIDI {pitches:?}, WAV peak {} dBFS, one undo restored the project",
		output.file.peak_db
	);
}
