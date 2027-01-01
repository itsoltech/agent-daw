use super::*;

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn delivery_capture_processed_bars_on_a_muted_track() {
	let mut live = Live::new();
	let source = live.root().join("pulses.wav");
	let mut samples = vec![0.0; 11 * 48_000];
	// The first pulse ends before bar two. Only its echo lands inside the print.
	for start in [90_000, 144_000, 239_000, 464_000] {
		for (i, sample) in samples[start..start + 2400].iter_mut().enumerate() {
			*sample = 0.6 * (std::f32::consts::TAU * i as f32 / 100.0).sin();
		}
	}
	write_mono(&source, 48_000, &samples);
	let mut before = Project::new("Capture");
	let mut track = Track::new("Pulses", TrackKind::Audio);
	track.clips.push(Clip::audio(
		"Pulses",
		Tick::ZERO,
		Tick::from_beats(22.0),
		&source,
	));
	before.tracks.push(track);
	before.master.inserts.push(
		Device::builtin("delay", "Echo")
			.with_param("sync", 0.0)
			.with_param("time", 250.0)
			.with_param("feedback", 0.0)
			.with_param("mix", 100.0),
	);
	before.master.volume_db = -4.0;
	let reference = render_left(&before, 20.0);
	let expected = &reference[96_000..480_000];
	assert!(expected[6000..8400].iter().any(|v| v.abs() > 0.05));
	live.start(before.clone());
	let turn = live
		.ask(
			"Capture the processed stereo master including the echo for bars 2 through 5 inclusive. \
			 Put those four bars in one aligned clip on a new muted audio track. Keep the 48 kHz \
			 WAV in the session's Audio folder, with no extra tail. Leave the existing mix alone.",
		)
		.await;

	assert!(turn.edited);
	assert_eq!(turn.results("print_mix").len(), 1);
	let print = turn.result("print_mix");
	let mut original = turn.project.clone();
	let added = original.tracks.pop().unwrap();
	assert!(original == before, "the source project was changed");
	assert_eq!(added.kind, TrackKind::Audio);
	assert!(added.channel.mute && added.input.is_none() && added.channel.sends.is_empty());
	assert_eq!(added.clips.len(), 1);
	let clip = &added.clips[0];
	assert_eq!(print["track_id"], json!(added.id));
	assert_eq!(print["clip_id"], json!(clip.id));
	assert_eq!(clip.start, Tick::from_beats(4.0));
	assert_eq!(clip.length, Tick::from_beats(16.0));
	let ClipContent::Audio {
		file,
		offset_seconds,
		gain_db,
		..
	} = &clip.content
	else {
		panic!("expected an audio clip");
	};
	assert_eq!((*offset_seconds, *gain_db), (0.0, 0.0));
	assert_eq!(print["path"], json!(file));
	assert!(file.is_file());
	assert_eq!(
		file.canonicalize().unwrap().parent().unwrap(),
		live.root().canonicalize().unwrap().join("Audio")
	);
	let mut wav = hound::WavReader::open(file).unwrap();
	assert_eq!(wav.spec().sample_rate, 48_000);
	assert_eq!(wav.spec().channels, 2);
	assert_eq!(wav.duration() as usize, expected.len());
	let mut audio = wav.samples::<f32>();
	for (frame, sample) in expected.iter().enumerate() {
		for _ in 0..2 {
			let actual = audio.next().unwrap().unwrap();
			assert!(
				(actual - sample).abs() < 1e-6,
				"incorrect mix at frame {frame}"
			);
		}
	}
	assert!(
		render_left(&turn.project, 20.0) == reference,
		"print doubled the mix"
	);
	live.check_undo(&before);
}

fn write_master(path: &Path, rate: u32, peak: f32) {
	// Identical rhythms at different levels. Brief accents constrain the common gain.
	let samples: Vec<_> = (0..2 * rate)
		.map(|i| {
			let level = if i % (rate / 2) < rate / 50 { 1.0 } else { 0.2 };
			let phase = std::f64::consts::TAU * 400.0 * f64::from(i) / f64::from(rate);
			peak * level * phase.sin() as f32
		})
		.collect();
	write_mono(path, rate, &samples);
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn delivery_encode_the_actual_leveled_master() {
	let mut live = Live::new();
	let files = ["soft.wav", "full.wav"].map(|name| live.root().join(name));
	write_master(&files[0], 44_100, 0.215);
	write_master(&files[1], 48_000, 0.86);
	let originals = files.each_ref().map(|p| std::fs::read(p).unwrap());
	live.start(Project::new("Listening copies"));
	let turn = live
		.ask(
			"Make listening copies of soft.wav and full.wav in that order. Use one common gain \
		 for the album toward -20 LUFS with a -3 dBTP ceiling and keep both native rates. \
		 Save the two WAVs in a new folder named Masters. Then use the second leveled WAV \
		 to make 128 kbps AAC and Vorbis previews. Keep both encodes and both decodes in \
		 a new folder named Checks. Preserve the originals and leave the project alone.",
		)
		.await;
	assert!(!turn.edited);
	let album = turn.result("analyze_album");
	let codecs = turn.result("preview_codec");
	let masters = live.root().join("Masters");
	let checks = live.root().join("Checks");
	assert_eq!(std::fs::read_dir(live.root()).unwrap().count(), 4);
	assert_eq!(std::fs::read_dir(&masters).unwrap().count(), 2);
	assert_eq!(std::fs::read_dir(&checks).unwrap().count(), 4);
	assert_eq!(album["target_lufs"], -20.0);
	assert_eq!(album["true_peak_db"], -3.0);
	let db = album["shared"]["gain_db"].as_f64().unwrap();
	assert!(db < -1.0);
	let gain = 10.0_f32.powf(db as f32 / 20.0);
	for (i, source) in files.iter().enumerate() {
		assert_eq!(std::fs::read(source).unwrap(), originals[i]);
		let file = masters.join(format!("{:03}.wav", i + 1));
		let mut input = hound::WavReader::open(source).unwrap();
		let mut output = hound::WavReader::open(&file).unwrap();
		assert_eq!(input.spec(), output.spec());
		assert_eq!(input.duration(), output.duration());
		for (a, b) in input.samples::<f32>().zip(output.samples::<f32>()) {
			assert!((a.unwrap() * gain - b.unwrap()).abs() < 1e-6);
		}
	}
	let path = Path::new(codecs["path"].as_str().unwrap());
	assert_eq!(
		path.canonicalize().unwrap(),
		masters.join("002.wav").canonicalize().unwrap()
	);
	assert_eq!(
		codecs["reference"],
		album["tracks"][1]["output"]["measured"]
	);
	assert_eq!(codecs["bitrate_kbps"], 128);
	for (i, (name, signature)) in [("preview.m4a", b"ftyp"), ("preview.ogg", b"OggS")]
		.iter()
		.enumerate()
	{
		let encoded = std::fs::read(checks.join(name)).unwrap();
		assert!(encoded.windows(4).take(5).any(|s| s == *signature));
		let row = &codecs["previews"][i];
		assert_eq!(row["encoded_file"], *name);
		let mut wav =
			hound::WavReader::open(checks.join(row["decoded_file"].as_str().unwrap())).unwrap();
		assert_eq!(wav.spec().sample_rate, 48_000);
		assert_eq!(wav.spec().channels, 1);
		assert_eq!(row["decoded"]["frames"], wav.duration());
		let samples = wav.samples::<f32>().map(Result::unwrap).collect::<Vec<_>>();
		assert!(samples.iter().all(|v| v.is_finite()));
		assert!(samples.iter().any(|v| v.abs() > 0.1));
		let clipped = samples.iter().filter(|v| v.abs() >= 1.0).count();
		assert_eq!(row["decoded"]["clipped_samples"], clipped);
	}
}

#[tokio::test]
#[ignore = "requires live Codex and CLIProxyAPI"]
async fn delivery_ordered_masters_and_decoded_codec_report() {
	let mut live = Live::new();
	let soft = live.root().join("soft.wav");
	let full = live.root().join("full.wav");
	write_master(&soft, 44_100, 0.215);
	write_master(&full, 48_000, 0.86);
	let originals = [&soft, &full].map(|path| std::fs::read(path).unwrap());
	live.start(Project::new("Delivery"));
	let entry_count = std::fs::read_dir(live.root()).unwrap().count();
	let turn = live
		.ask(
			"Report only. In the session folder, play order is soft.wav then full.wav. Measure \
			 them together as an album and recommend one common gain toward -12 LUFS, preserving \
			 their contrast and keeping both below -2 dBTP. Also encode and decode full.wav \
			 locally as AAC and Vorbis at 128 kbps each. Compare each decode's integrated loudness, \
			 true peak and clipped sample count with the original. Leave no output files or \
			 folders, and don't change the project or the originals.",
		)
		.await;

	assert!(!turn.edited);
	let album = turn.result("analyze_album");
	let codec = turn.result("preview_codec");
	for name in ["analyze_album", "preview_codec"] {
		for report in turn.results(name) {
			assert_eq!(report["outputs"], json!([]));
		}
	}
	let db = |v: &Value| v.as_f64().unwrap();
	assert_eq!(db(&album["target_lufs"]), -12.0);
	assert_eq!(db(&album["true_peak_db"]), -2.0);
	let tracks = album["tracks"].as_array().unwrap();
	assert_eq!(tracks.len(), 2);
	let gain = db(&album["shared"]["gain_db"]);
	assert_eq!(album["shared"]["peak_limited"], true);
	for (i, (path, rate)) in [(&soft, 44_100), (&full, 48_000)].into_iter().enumerate() {
		let row = &tracks[i];
		assert_eq!(row["number"], i + 1);
		assert_eq!(
			Path::new(row["path"].as_str().unwrap())
				.canonicalize()
				.unwrap(),
			path.canonicalize().unwrap()
		);
		assert_eq!(row["source"]["sample_rate"], rate);
		assert_eq!(row["source"]["frames"], rate * 2);
		assert_eq!(db(&row["shared"]["gain_db"]), gain);
		let projected = db(&row["shared"]["estimated_lufs"]);
		assert!((projected - db(&row["source"]["lufs_integrated"]) - gain).abs() < 0.001);
		let peak = db(&row["shared"]["estimated_true_peak_db"]);
		assert!(peak <= -2.0);
		assert!((peak - db(&row["source"]["true_peak_db"]) - gain).abs() < 0.001);
	}
	let quiet = db(&tracks[0]["source"]["lufs_integrated"]);
	let loud = db(&tracks[1]["source"]["lufs_integrated"]);
	assert!((loud - quiet - 12.04).abs() < 0.1);
	assert!((quiet..loud).contains(&db(&album["album_lufs"])));
	assert!((db(&tracks[1]["shared"]["estimated_true_peak_db"]) + 2.0).abs() < 0.01);

	assert_eq!(codec["path"], tracks[1]["path"]);
	assert_eq!(codec["bitrate_kbps"], 128);
	let reference = &codec["reference"];
	assert_eq!(reference, &tracks[1]["source"]);
	assert_eq!(reference["clipped_samples"], 0);
	let rows = codec["previews"].as_array().unwrap();
	assert_eq!(rows.len(), 2);
	for format in ["aac", "vorbis"] {
		let row = rows.iter().find(|r| r["codec"] == format).unwrap();
		let decoded = &row["decoded"];
		assert_eq!(decoded["sample_rate"], 48_000);
		assert_eq!(decoded["channels"], 1);
		assert!(decoded["frames"].as_u64().unwrap().abs_diff(96_000) <= 2048);
		assert_ne!(decoded["true_peak_db"], reference["true_peak_db"]);
		assert!(db(&row["delta"]["true_peak_db"]).abs() < 3.0);
		assert!(db(&row["delta"]["lufs_integrated"]).abs() < 1.0);
		for field in ["lufs_integrated", "true_peak_db", "clipped_samples"] {
			let change = db(&decoded[field]) - db(&reference[field]);
			assert!((change - db(&row["delta"][field])).abs() < 0.0001);
		}
	}
	assert_eq!(std::fs::read_dir(live.root()).unwrap().count(), entry_count);
	for (path, original) in [&soft, &full].into_iter().zip(originals) {
		assert!(
			std::fs::read(path).unwrap() == original,
			"master was overwritten"
		);
	}
}
