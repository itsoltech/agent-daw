use super::*;

fn vocal_take(project: &mut Project, name: &str, file: PathBuf, start: f64, length: f64) {
	let mut track = Track::new(name, TrackKind::Audio);
	track.clips.push(Clip::audio(
		name,
		Tick::from_beats(start),
		Tick::from_beats(length),
		file,
	));
	project.tracks.push(track);
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn vocals_second_word_in_two_local_recordings() {
	let mut live = Live::new();
	let paths = std::env::var_os("CADENZA_TEST_ASR_TAKES")
		.expect("set CADENZA_TEST_ASR_TAKES to the two authorized speech fixtures");
	let files: Vec<_> = std::env::split_paths(&paths).collect();
	assert_eq!(files.len(), 2);
	let mut before = Project::new("Vocal timing");
	for (name, source) in ["Vocal A", "Vocal B"].into_iter().zip(files) {
		let file = live.root().join(format!("{name}.wav"));
		std::fs::copy(source, &file).unwrap();
		vocal_take(&mut before, name, file, 0.0, 9.0);
	}
	live.start(before.clone());
	let turn = live
		.ask(
			"Use local speech recognition on both vocal recordings. For each take, tell me the \
			 start and end in seconds of the second time you hear the word 'morning'. Use a \
			 65% confidence threshold and label the result uncertain if an earlier occurrence \
			 is unclear. Leave the project untouched.",
		)
		.await;
	assert!(!turn.edited);
	assert_eq!(turn.project, before);
	// Either one combined lookup or one lookup per take is acceptable.
	let results = turn.results("locate_words");
	let mut uncertain_count = 0;
	for track in &before.tracks {
		let id = json!(track.clips[0].id);
		let hit = results
			.iter()
			.rev()
			.filter(|r| {
				r["occurrence"] == 2
					&& r["word"]
						.as_str()
						.is_some_and(|word| word.eq_ignore_ascii_case("morning"))
			})
			.find_map(|r| r["matches"].as_array()?.iter().find(|m| m["clip_id"] == id))
			.expect("expected a second occurrence for each take");
		assert_eq!(hit["source"], "local_asr");
		assert_eq!(hit["occurrences"], 2);
		let start = hit["start_seconds"].as_f64().unwrap();
		let end = hit["end_seconds"].as_f64().unwrap();
		assert!(
			(2.6..3.4).contains(&start) && end > start && end <= 4.08,
			"{hit}"
		);
		assert!(hit["confidence"].as_f64().unwrap() >= 0.65);
		// Both second words are strong. Only one recording has a weak first word.
		let earlier = hit["earlier_uncertain"].as_bool().unwrap();
		assert_eq!(hit["uncertain"], earlier);
		assert_eq!(hit["status"], if earlier { "uncertain" } else { "located" });
		uncertain_count += usize::from(earlier);
	}
	assert_eq!(uncertain_count, 1);
	assert!(turn.reply.to_lowercase().contains("uncertain"));
}

fn write_inhale(path: &Path, mut seed: u32) {
	let mut noise = || {
		seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
		(seed as f32 / u32::MAX as f32 - 0.5) * 0.18
	};
	// At 16 kHz, a 500 ms inhale follows a 200 ms rest. The bright
	// consonant touches its trailing edge and must remain unattenuated.
	let mut samples = vec![0.0; 3200];
	let mut last = noise();
	for i in 0..8000 {
		let n = noise();
		let envelope = (std::f32::consts::PI * i as f32 / 8000.0).sin();
		samples.push(envelope * (n + last) * 0.4);
		last = n;
	}
	for _ in 0..3200 {
		let n = noise();
		samples.push(n - last);
		last = n;
	}
	samples.extend([0.0; 1600]);
	write_mono(path, 16000, &samples);
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn vocals_preview_then_reduce_only_overlapping_inhales() {
	let mut live = Live::new();
	let mut before = Project::new("Backing vocals");
	for (name, seed, start) in [("Backing A", 13, 0.0), ("Backing B", 93, 0.25)] {
		let file = live.root().join(format!("{name}.wav"));
		write_inhale(&file, seed);
		vocal_take(&mut before, name, file, start, 2.0);
	}
	let dry = render_left(&before, 2.5);
	live.start(before.clone());
	let first = live
		.ask(
			"Preview a 9 dB reduction on both backing vocals only where their inhales overlap. \
			 Protect the adjacent consonants. Tell me the proposed time range and wait for my \
			 approval before changing anything.",
		)
		.await;
	assert!(!first.edited);
	assert_eq!(first.project, before);
	assert!(
		first
			.calls
			.iter()
			.all(|c| c.name != "edit_breaths" || c.args["apply"] != true)
	);
	let preview = first.result("edit_breaths");
	assert_eq!(preview["applied"], false);
	assert_eq!(preview["applied_count"], 0);
	assert_eq!(preview["overlap_only"], true);
	assert_eq!(preview["reduction_db"].as_f64(), Some(9.0));
	let regions = preview["regions"].as_array().unwrap();
	assert_eq!(regions.len(), 2);
	assert_ne!(regions[0]["clip_id"], regions[1]["clip_id"]);
	let start = regions[0]["song_start_seconds"].as_f64().unwrap();
	let end = regions[0]["song_end_seconds"].as_f64().unwrap();
	assert_eq!(
		regions[1]["song_start_seconds"],
		regions[0]["song_start_seconds"]
	);
	assert_eq!(
		regions[1]["song_end_seconds"],
		regions[0]["song_end_seconds"]
	);
	assert!((0.325..0.45).contains(&start) && (0.55..0.7).contains(&end));

	let second = live
		.ask(
			"Approved. Apply that exact preview to both takes now and leave everything else unchanged.",
		)
		.await;
	assert!(second.edited);
	let changes: Vec<_> = second
		.results("edit_breaths")
		.into_iter()
		.filter(|r| r["applied"] == true)
		.collect();
	assert_eq!(changes.len(), 1);
	assert_eq!(changes[0]["applied_count"], 2);
	assert_eq!(changes[0]["preview_id"], preview["preview_id"]);
	assert_eq!(changes[0]["regions"], preview["regions"]);
	let wet = render_left(&second.project, 2.5);
	assert_eq!(dry.len(), wet.len());
	let gain = cadenza_core::db_to_gain(-9.0);
	let ramp = preview["ramp_seconds"].as_f64().unwrap();
	let mut inhale_peak = 0.0_f32;
	let mut consonant_peak = 0.0_f32;
	for (frame, (&original, &edited)) in dry.iter().zip(&wet).enumerate() {
		let time = frame as f64 / 48000.0;
		if !(start..end).contains(&time) {
			assert_eq!(edited, original, "unexpected edit at {time} s");
			if (0.7..0.9).contains(&time) {
				consonant_peak = consonant_peak.max(original.abs());
			}
		} else if (start + ramp..end - ramp).contains(&time) {
			inhale_peak = inhale_peak.max(original.abs());
			assert!(
				(edited - original * gain).abs() < 1e-6,
				"wrong gain at {time} s"
			);
		}
	}
	assert!(inhale_peak > 0.01 && consonant_peak > 0.01);
	live.check_undo(&before);
}
