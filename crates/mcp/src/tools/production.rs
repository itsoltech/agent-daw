//! Producer review. Keep the same graph running across section boundaries so
//! sends, automation, compressor release and anacrusis notes carry through.
mod arrangement;
#[cfg(test)]
mod tests;

use cadenza_analysis::{
	Analyzer, FLOOR_DB, LevelStats,
	levels::Levels,
	loudness::LoudnessMeter,
	translation::{TranslationMeter, TranslationStats},
};
use cadenza_core::Tick;
use cadenza_engine::analysis::visit_render_taps;
use cadenza_model::Project;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{diagnostics, mix::AnalysisInput};
use crate::{McpError, convert::tick_to_beats};

const MAX_SECTIONS: usize = 16;
const MAX_FRAMES: u64 = 48_000 * 60 * 30;

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewArgs {
	/// First beat in quarter notes, zero based (default 0). A range starts with an offline seek.
	pub start_beat: Option<f64>,
	/// Exclusive end beat (default end of project). An explicit end excludes effect tails.
	pub end_beat: Option<f64>,
	/// Offline rate in Hz (default 48000). Limit 86,400,000 frames per review.
	pub sample_rate: Option<u32>,
	/// Group 1..32 bars at a time (max 16 sections). Omit to use markers or an adaptive bar grid.
	pub bars_per_section: Option<u32>,
	/// Include final effect decay in the master only. Defaults to true when end_beat is omitted.
	pub tail: Option<bool>,
}

struct Span {
	start: Tick,
	end: Tick,
	name: String,
}

fn spans(
	project: &Project,
	start: Tick,
	end: Tick,
	bars: Option<u32>,
) -> Result<(&'static str, Vec<Span>), McpError> {
	let meter = project.meter();
	let mut cuts = vec![start];
	let mut source = "markers";
	if bars.is_none() {
		for marker in &project.markers {
			if marker.tick > start && marker.tick < end && cuts.last() != Some(&marker.tick) {
				cuts.push(marker.tick);
				if cuts.len() > MAX_SECTIONS {
					break;
				}
			}
		}
	}
	// Too many cues (or no internal marker) -> keep the whole range on a coarser grid.
	if cuts.len() == 1 || cuts.len() > MAX_SECTIONS {
		source = "bars";
		cuts.truncate(1);
		let first = meter.bar_at(start).index;
		let count = meter.bar_at(Tick(end.0 - 1)).index - first + 1;
		let step = match bars {
			Some(b @ 1..=32) => i64::from(b),
			Some(_) => return Err(McpError::Invalid("bars_per_section must be 1..32".into())),
			None => 8.max((count + MAX_SECTIONS as i64 - 1) / MAX_SECTIONS as i64),
		};
		for i in 1..=MAX_SECTIONS {
			let tick = meter.bar_start(first + i as i64 * step);
			if tick >= end {
				break;
			}
			if i == MAX_SECTIONS {
				return Err(McpError::Invalid(
					"more than 16 sections: shorten the range or omit bars_per_section".into(),
				));
			}
			cuts.push(tick);
		}
	}
	cuts.sort_unstable();
	cuts.dedup();
	cuts.push(end);
	let spans = cuts
		.windows(2)
		.map(|pair| {
			let (start, end) = (pair[0], pair[1]);
			let name = project
				.markers
				.iter()
				.find(|m| m.tick == start && !m.name.trim().is_empty())
				.map(|m| {
					m.name
						.chars()
						.filter(|c| !c.is_control())
						.take(36)
						.collect()
				})
				.unwrap_or_else(|| format!("Bar {}", meter.bar_at(start).index + 1));
			Span { start, end, name }
		})
		.collect();
	Ok((source, spans))
}

fn round(db: f32) -> f64 {
	(f64::from(db) * 100.0).round() / 100.0
}

fn audible(db: f32) -> Option<f64> {
	(db > FLOOR_DB).then(|| round(db))
}

#[derive(Serialize)]
struct Section {
	name: String,
	start_beat: f64,
	end_beat: f64,
	lufs: Option<f64>,
	delta_lu: Option<f64>,
	entry_delta_lu: Option<f64>,
	#[serde(skip)]
	exit_lufs: Option<f64>,
	bass_rms_db: Option<f64>,
	bass_mono_loss_db: Option<f64>,
	mono_loss_db: Option<f64>,
	phone_loss_db: Option<f64>,
	clipped_samples: u64,
}

struct SectionMeter {
	loudness: LoudnessMeter,
	translation: TranslationMeter,
	levels: Levels,
	entry: LoudnessMeter,
	exit: LoudnessMeter,
	window: u64,
	consumed: u64,
}

impl SectionMeter {
	fn new(rate: u32) -> Self {
		Self {
			loudness: LoudnessMeter::new(rate),
			translation: TranslationMeter::new(rate),
			levels: Levels::default(),
			entry: LoudnessMeter::new(rate),
			exit: LoudnessMeter::new(rate),
			window: u64::from(rate),
			consumed: 0,
		}
	}

	fn push(&mut self, l: &[f32], r: &[f32], remaining: u64) {
		// Compare equal one-second windows touching the transition. A whole
		// section average can hide a breath immediately before the downbeat.
		let len = l.len() as u64;
		let first = self.window.saturating_sub(self.consumed).min(len) as usize;
		let last = self.window.saturating_sub(remaining).min(len) as usize;
		if first > 0 {
			self.entry.push(&l[..first], &r[..first]);
		}
		if last > 0 {
			self.exit.push(&l[l.len() - last..], &r[r.len() - last..]);
		}
		self.consumed += len;
		self.loudness.push(l, r);
		self.translation.push(l, r);
		self.levels.push(l, r);
	}

	fn finish(self, span: Span, prev: Option<&Section>) -> Section {
		let stats = self.translation.finish();
		let lufs = audible(self.loudness.integrated());
		let delta = |now: Option<f64>, before: Option<f64>| {
			now.zip(before).map(|(a, b)| round((a - b) as f32))
		};
		let delta_lu = delta(lufs, prev.and_then(|s| s.lufs));
		let edge = |meter: &LoudnessMeter| {
			if self.consumed >= self.window {
				audible(meter.integrated())
			} else {
				None
			}
		};
		let entry_delta_lu = delta(edge(&self.entry), prev.and_then(|s| s.exit_lufs));
		Section {
			name: span.name,
			start_beat: tick_to_beats(span.start),
			end_beat: tick_to_beats(span.end),
			lufs,
			delta_lu,
			entry_delta_lu,
			exit_lufs: edge(&self.exit),
			bass_rms_db: audible(stats.bass_rms_db),
			bass_mono_loss_db: stats.bass_mono_loss_db.map(round),
			mono_loss_db: stats.broadband_mono_loss_db.map(round),
			phone_loss_db: stats.phone_loss_db.map(round),
			clipped_samples: self.levels.clipped,
		}
	}
}

// A short audition list, in priority order. Report the worst affected passage
// per test. A static loudness contour alone says nothing about musical intent.
fn checks(master: &LevelStats, sections: &[Section]) -> Vec<Value> {
	let mut out = vec![];
	let mut add = |kind: &str, section: Option<&Section>, value: f64, cue: &str| {
		out.push(
			json!({"kind":kind,"start_beat":section.map(|s|s.start_beat),
			"end_beat":section.map(|s|s.end_beat),"value":value,"suggestion":cue}),
		);
	};
	if master.clipped_samples > 0 {
		add(
			"clipped_samples",
			sections
				.iter()
				.filter(|s| s.clipped_samples > 0)
				.max_by_key(|s| s.clipped_samples),
			master.clipped_samples as f64,
			"Locate peaks in the busiest clipped section or tail. Check gain before the limiter.",
		);
	} else if master.true_peak_db > 0.0 {
		add(
			"true_peak_dbtp",
			None,
			round(master.true_peak_db),
			"Check intersample peaks and the encoded file before delivery.",
		);
	}
	let worst = |get: fn(&Section) -> Option<f64>| {
		sections
			.iter()
			.filter_map(|s| Some((s, get(s)?)))
			.max_by(|a, b| a.1.total_cmp(&b.1))
	};
	if let Some((s, loss)) = worst(|s| s.bass_mono_loss_db)
		&& loss > 3.1
	{
		add(
			"bass_mono_loss_db",
			Some(s),
			loss,
			"Compare kick and bass in mono. Check side energy and layer polarity before narrowing the lows.",
		);
	}
	if let Some((s, loss)) = worst(|s| s.mono_loss_db)
		&& loss > 3.1
	{
		add(
			"mono_loss_db",
			Some(s),
			loss,
			"Check the hook in mono with wide layers and stereo returns bypassed in turn.",
		);
	}
	if let Some((s, loss)) = worst(|s| {
		let loss = s.phone_loss_db?;
		(loss - s.mono_loss_db? > 6.0).then_some(loss)
	}) && loss > 9.0
	{
		add(
			"phone_loss_db",
			Some(s),
			loss,
			"Check if the hook survives small speakers. Try a quiet midrange harmonic if the bass carries the melody.",
		);
	}
	if let Some((s, delta)) = worst(|s| s.delta_lu.map(f64::abs))
		&& delta >= 5.0
	{
		add(
			"section_delta_lu",
			Some(s),
			s.delta_lu.unwrap(),
			"Audition the transition at its original level. Keep an intentional break or lift.",
		);
	}
	out
}

fn translation(stats: TranslationStats) -> Value {
	json!({
		"broadband_mono_loss_db": stats.broadband_mono_loss_db.map(round),
		"bass_mono_loss_db":stats.bass_mono_loss_db.map(round),
		"bass_correlation":stats.bass_correlation.map(round),
		"bass_rms_db":audible(stats.bass_rms_db),
		"phone_loss_db":stats.phone_loss_db.map(round),
		"dc_db":audible(stats.dc_db),
	})
}

pub async fn review_production(input: AnalysisInput, args: ReviewArgs) -> Result<Value, McpError> {
	diagnostics::blocking(move || review(input, args)).await
}

fn review(input: AnalysisInput, args: ReviewArgs) -> Result<Value, McpError> {
	let mut opts = diagnostics::options(&input, args.start_beat, args.end_beat, args.sample_rate)?;
	let project = &input.project;
	let rate = opts.sample_rate;
	let end = opts.end.unwrap_or_else(|| project.end_tick());
	if args.tail == Some(true) && opts.end.is_some() {
		return Err(McpError::Invalid(
			"omit end_beat to include the final effect tail".into(),
		));
	}
	if args.tail == Some(false) {
		opts.end = Some(end);
	}
	let sample = |t| project.tempo.tick_to_sample(t, f64::from(rate));
	let start_frame = sample(opts.start);
	let body_frames = sample(end) - start_frame;
	if body_frames > MAX_FRAMES {
		return Err(McpError::Invalid(
			"review exceeds 86,400,000 frames. Choose a shorter beat range.".into(),
		));
	}
	let (source, ranges) = spans(project, opts.start, end, args.bars_per_section)?;
	let mut master = Analyzer::new(rate);
	let mut overall = TranslationMeter::new(rate);
	let mut sections = Vec::with_capacity(ranges.len());
	// At an extreme tempo and low sample rate adjacent markers may
	// land on the same frame. A zero-frame span cannot be measured.
	let mut ranges = ranges
		.into_iter()
		.filter(|s| sample(s.end) > sample(s.start))
		.map(|s| (sample(s.end) - start_frame, s))
		.peekable();
	let mut section = SectionMeter::new(rate);
	let mut frames = 0u64;
	let mut left = [0.0; 512];
	let mut right = [0.0; 512];
	let mut fill = 0;
	let warnings = visit_render_taps(project, &opts, &[], |[l, r], _| {
		left[fill] = l;
		right[fill] = r;
		fill += 1;
		frames += 1;
		let boundary = ranges.peek().is_some_and(|(last, _)| *last == frames);
		if fill == left.len() || boundary {
			master.push(&left[..fill], &right[..fill]);
			overall.push(&left[..fill], &right[..fill]);
			if let Some((end_frame, _)) = ranges.peek() {
				section.push(&left[..fill], &right[..fill], *end_frame - frames);
			}
			fill = 0;
			if boundary {
				let (_, span) = ranges.next().unwrap();
				let done = std::mem::replace(&mut section, SectionMeter::new(rate));
				sections.push(done.finish(span, sections.last()));
			}
		}
	})?;
	// Only the tail can leave a partial block after the last section.
	master.push(&left[..fill], &right[..fill]);
	overall.push(&left[..fill], &right[..fill]);
	let master = master.finish();
	let checks = checks(&master, &sections);
	let arrangement = arrangement::inspect(project, opts.start, end);
	Ok(json!({
		"sample_rate":rate, "frames":frames,"tail_frames":frames-body_frames,
		"start_beat":tick_to_beats(opts.start),"end_beat":tick_to_beats(end),
		"master":{"lufs_integrated":audible(master.lufs_integrated),
			"true_peak_db":audible(master.true_peak_db),"rms_db":audible(master.rms_db),
			"crest_factor_db":(master.rms_db>FLOOR_DB).then(||round(master.crest_factor_db)),
			"clipped_samples":master.clipped_samples},
		"translation":translation(overall.finish()),"section_source":source,
		"sections":sections,"checks":checks,"arrangement":arrangement,"warnings":warnings,
		"interpretation":"Quarter notes from zero. delta_lu compares adjacent sections without the tail. entry_delta_lu compares the seconds immediately after and before a cut. Positive losses compare stereo energy to mono, bass below 120 Hz, or a 250 Hz to 6 kHz mono proxy. Null means unavailable. Check suggestions by ear and preserve intentional repetition."
	}))
}
