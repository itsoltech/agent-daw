//! Listening prompts from written MIDI attacks in complete song bars.
//! Compare the actual events, independent of clip boundaries and note IDs.

use std::collections::{HashMap, HashSet};

use cadenza_analysis::roles::{Role, infer_role};
use cadenza_core::{BarInfo, Tick, TrackId};
use cadenza_model::{Output, Project, Track, TrackKind};
use schemars::JsonSchema;
use serde::Serialize;

const MAX_BARS: usize = 1024;
const MAX_TRACKS: usize = 256;
const MAX_CLIPS: usize = 32_768;
const MAX_NOTES: usize = 262_144;
const MAX_FINDINGS: usize = 6;
const MIN_BARS: usize = 8;

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Arrangement {
	/// Complete bars in the inspected range. Partial edge bars are excluded.
	pub full_bars: usize,
	/// Pitched MIDI parts reviewed after excluding rhythm and sequencer roles.
	pub tracks_analyzed: usize,
	pub notes_analyzed: usize,
	/// A scan budget or the six-finding output limit was reached.
	pub truncated: bool,
	pub findings: Vec<Finding>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrangementFindingKind {
	ExactPhraseRepeat,
	FlatVelocityAndDensity,
}

#[derive(Debug, Serialize, JsonSchema)]
#[schemars(rename = "ArrangementFinding")]
pub struct Finding {
	pub kind: ArrangementFindingKind,
	pub track_id: TrackId,
	/// Absolute quarter notes from song start.
	pub start_beat: f64,
	/// Exclusive end in absolute quarter notes.
	pub end_beat: f64,
	pub bars: usize,
	/// Minimum and maximum written note attacks per bar, counting chord voices.
	pub notes_per_bar: [usize; 2],
	/// Minimum and maximum velocities in MIDI units, before instrument processing.
	pub velocity_range: [u8; 2],
	#[serde(skip_serializing_if = "Option::is_none")]
	pub phrase_bars: Option<usize>,
	/// Number of complete consecutive statements, including the first.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub repetitions: Option<usize>,
	pub suggestion: String,
}

impl Finding {
	fn priority(&self) -> (bool, usize) {
		(self.phrase_bars.is_some(), self.bars)
	}
}

// Respect the main signal path, including a soloed bus or containing folder.
// An excluded source might still feed a sidechain, so draw no mix conclusions.
fn active(track: &Track, tracks: &HashMap<TrackId, &Track>, solo: bool) -> bool {
	let mut heard = !solo;
	let mut current = track;
	let mut hops = 0;
	loop {
		let mut node = current;
		loop {
			hops += 1;
			if node.channel.mute || hops > MAX_TRACKS * 2 {
				return false;
			}
			heard |= node.channel.solo;
			let Some(id) = node.folder else { break };
			let Some(folder) = tracks.get(&id) else {
				return false;
			};
			node = folder;
		}
		let Output::Bus(id) = current.channel.output else {
			return heard;
		};
		let Some(bus) = tracks.get(&id) else {
			return false;
		};
		current = bus;
	}
}

fn candidate(track: &Track) -> bool {
	if track.kind != TrackKind::Instrument
		|| track.freeze.is_some()
		|| track.velocity_variation > 0
		|| track.arpeggiator.as_ref().is_some_and(|a| a.enabled)
	{
		return false;
	}
	let instrument = track.instrument.as_ref();
	let id = instrument.and_then(|d| d.builtin_id());
	if matches!(id, Some("drum_machine" | "drum_sampler" | "drum_designer"))
		|| instrument.is_some_and(|d| {
			d.bypass
				|| !d.modulators.is_empty()
				|| (id == Some("instrument_rack")
					&& d.params.get("drum_mute").is_some_and(|v| *v < 0.5))
		}) {
		return false;
	}
	let role = infer_role(&track.name, id, &[]);
	if matches!(
		role,
		Role::Drums | Role::Bass | Role::Kick | Role::Perc | Role::Fx
	) {
		return false;
	}
	const LOCKED: &[&str] = &[
		"arp",
		"arps",
		"arpeggio",
		"arpeggiator",
		"arpeggiated",
		"seq",
		"sequence",
		"sequencer",
		"sequenced",
		"ostinato",
		"drone",
		"subbass",
		"hihat",
	];
	!track
		.name
		.split(|c: char| !c.is_alphanumeric())
		.any(|word| LOCKED.iter().any(|label| word.eq_ignore_ascii_case(label)))
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Attack {
	offset: i64,
	pitch: u8,
	length: i64,
	velocity_bits: u32,
}

impl Attack {
	fn velocity(&self) -> u8 {
		(f32::from_bits(self.velocity_bits) * 127.).round() as u8
	}
}

struct Bar {
	info: BarInfo,
	notes: Vec<Attack>,
	expressive: bool,
	linked: bool,
}

impl Bar {
	// A printed arpeggio can have no processor or role label left. Protect
	// a fast figure that cycles twice inside every bar with the same gates.
	fn cycling(&self) -> bool {
		let (first, second) = self.notes.split_at(self.notes.len() / 2);
		first.len() >= 4
			&& first.len() == second.len()
			&& first.iter().zip(second).all(|(a, b)| {
				a.pitch == b.pitch
					&& a.length == b.length
					&& b.offset - a.offset == self.info.length.0 / 2
			})
	}

	fn flat(&self) -> Option<u8> {
		let v = self.notes.first()?.velocity();
		self.notes.iter().all(|n| n.velocity() == v).then_some(v)
	}
}

// Keep one strongest passage per track. Counts alone never indicate a problem.
// Require multiple distinct attacks and pitches, excluding low-register patterns.
fn consider(best: &mut Option<Finding>, id: TrackId, bars: &[Bar], phrase: Option<usize>) {
	if bars.len() < MIN_BARS
		|| best
			.as_ref()
			.is_some_and(|f| f.priority() >= (phrase.is_some(), bars.len()))
	{
		return;
	}
	let mut pitches = 0_u128;
	let mut onsets = 0;
	let mut density = [usize::MAX, 0];
	let mut velocity = [127, 0];
	for bar in bars {
		density[0] = density[0].min(bar.notes.len());
		density[1] = density[1].max(bar.notes.len());
		onsets += bar.notes.chunk_by(|a, b| a.offset == b.offset).count();
		for n in &bar.notes {
			pitches |= 1_u128 << n.pitch;
			let v = n.velocity();
			velocity[0] = velocity[0].min(v);
			velocity[1] = velocity[1].max(v);
		}
	}
	if onsets < bars.len() * 2
		|| pitches.count_ones() < 3
		|| pitches >> 50 == 0
		|| bars.iter().all(Bar::cycling)
	{
		return;
	}

	let (kind, suggestion) = if let Some(period) = phrase {
		let last = bars[bars.len() - period].info.start.beats();
		let link = if bars.iter().any(|b| b.linked) {
			" Unlink the chosen copy before a local edit."
		} else {
			""
		};
		(
			ArrangementFindingKind::ExactPhraseRepeat,
			format!(
				"Compare the last pass at beat {last:.2} with the first. If it needs an answer, try one changed ending or a rest and keep the pulse.{link}"
			),
		)
	} else {
		(
			ArrangementFindingKind::FlatVelocityAndDensity,
			"Listen for a phrase peak. If it is missing, try one velocity accent or leave space before the next entry. Keep deliberate evenness.".into(),
		)
	};
	*best = Some(Finding {
		kind,
		track_id: id,
		start_beat: bars[0].info.start.beats(),
		end_beat: bars.last().unwrap().info.end().beats(),
		bars: bars.len(),
		notes_per_bar: density,
		velocity_range: velocity,
		phrase_bars: phrase,
		repetitions: phrase.map(|period| bars.len() / period),
		suggestion,
	});
}

fn strongest(id: TrackId, bars: &[Bar]) -> Option<Finding> {
	let mut best = None;
	for run in
		bars.chunk_by(|a, b| !a.expressive && !b.expressive && a.info.signature == b.info.signature)
	{
		if run.len() < MIN_BARS {
			continue;
		}
		// At each period count adjacent equal bar pairs. One scan per
		// period finds repeated phrases even inside a single long clip.
		for period in 1..=8.min(run.len() / 4) {
			let mut matched = 0;
			for i in period..=run.len() {
				if i < run.len() && run[i].notes == run[i - period].notes {
					matched += 1;
					continue;
				}
				let count = 1 + matched / period;
				if count >= 4 {
					let first = i - matched - period;
					consider(
						&mut best,
						id,
						&run[first..first + count * period],
						Some(period),
					);
				}
				matched = 0;
			}
		}
		// Equal MIDI velocities alone are common. Require the same density
		// for eight consecutive bars and a fully populated melodic line.
		for flat in run.chunk_by(|a, b| {
			a.notes.len() >= 3
				&& a.notes.len() == b.notes.len()
				&& a.flat().is_some_and(|v| b.flat() == Some(v))
		}) {
			consider(&mut best, id, flat, None);
		}
	}
	best
}

pub(super) fn inspect(project: &Project, start: Tick, end: Tick) -> Arrangement {
	let mut report = Arrangement::default();
	let meter = project.meter();
	let mut bars = Vec::new();
	let mut at = start.max(Tick::ZERO);
	while at < end {
		let info = meter.bar_at(at);
		let Some(next) = info.start.0.checked_add(info.length.0) else {
			break;
		};
		if next > end.0 || next <= at.0 {
			break;
		}
		if info.start == at {
			if bars.len() == MAX_BARS {
				report.truncated = true;
				break;
			}
			bars.push(Bar {
				info,
				notes: Vec::new(),
				expressive: false,
				linked: false,
			});
		}
		at = Tick(next);
	}
	report.full_bars = bars.len();
	let Some(first) = bars.first() else {
		return report;
	};
	let from = first.info.start;
	let to = bars.last().unwrap().info.end();
	let tracks: HashMap<_, _> = project
		.tracks
		.iter()
		.take(MAX_TRACKS)
		.map(|t| (t.id, t))
		.collect();
	report.truncated |= project.tracks.len() > MAX_TRACKS;
	let solo = project.tracks.iter().any(|t| t.channel.solo);
	let automated: HashSet<_> = project
		.automation
		.iter()
		.filter(|l| {
			l.points.len() > 1 && l.points[0].tick < to && l.points.last().unwrap().tick > from
		})
		.filter_map(|l| l.address.track)
		.filter(|id| tracks.contains_key(id))
		.collect();
	let mut clips_left = MAX_CLIPS;
	let mut notes_left = MAX_NOTES;
	'tracks: for track in project.tracks.iter().take(MAX_TRACKS) {
		if !candidate(track) || automated.contains(&track.id) || !active(track, &tracks, solo) {
			continue;
		}
		for bar in &mut bars {
			bar.notes.clear();
			bar.expressive = false;
			bar.linked = false;
		}
		let mut attacks = 0;
		for clip in track.clips.iter().take_while(|c| c.start < to) {
			if clips_left == 0 {
				report.truncated = true;
				break 'tracks;
			}
			clips_left -= 1;
			if !clip.sounds()
				|| !clip.is_midi()
				|| clip.start.0.saturating_add(clip.length.0) <= from.0
			{
				continue;
			}
			let notes = clip.notes();
			let lo = notes.partition_point(|n| n.start.0 < (from.0 - clip.start.0).max(0));
			let hi = notes.partition_point(|n| n.start < clip.length.min(to - clip.start));
			if hi <= lo {
				continue;
			}
			if hi - lo > notes_left {
				report.truncated = true;
				break 'tracks;
			}
			notes_left -= hi - lo;
			let controlled = clip.controllers().iter().any(|lane| {
				lane.points
					.first()
					.is_some_and(|p| p.tick < clip.length.min(to - clip.start))
			});
			for n in &notes[lo..hi] {
				if n.velocity <= 0. || n.length.0 <= 0 || n.pitch >= 128 {
					continue;
				}
				let onset = clip.start + n.start;
				let i = bars.partition_point(|b| b.info.start <= onset) - 1;
				let bar = &mut bars[i];
				let length = n.length.0.min(clip.length.0 - n.start.0);
				bar.notes.push(Attack {
					offset: (onset - bar.info.start).0,
					pitch: n.pitch,
					length,
					velocity_bits: n.velocity.to_bits(),
				});
				bar.linked |= clip.link.is_some();
				bar.expressive |= controlled
					|| n.bend.first().is_some_and(|p| p.tick.0 < length)
					|| n.pressure.first().is_some_and(|p| p.tick.0 < length)
					|| n.timbre.first().is_some_and(|p| p.tick.0 < length);
				attacks += 1;
			}
		}
		if attacks == 0 {
			continue;
		}
		report.tracks_analyzed += 1;
		report.notes_analyzed += attacks;
		for bar in &mut bars {
			bar.notes.sort_unstable();
		}
		if let Some(finding) = strongest(track.id, &bars) {
			report.findings.push(finding);
		}
	}
	report
		.findings
		.sort_by_key(|f| std::cmp::Reverse(f.priority()));
	report.truncated |= report.findings.len() > MAX_FINDINGS;
	report.findings.truncate(MAX_FINDINGS);
	for finding in &mut report.findings {
		let i = project
			.markers
			.partition_point(|m| m.tick.beats() <= finding.start_beat);
		if let Some(marker) = project.markers.get(i)
			&& marker.tick.beats() < finding.end_beat
		{
			finding.suggestion.push_str(&format!(
				" Check the contrast across the marker at beat {:.2}.",
				marker.tick.beats()
			));
		}
	}
	report
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::{ClipId, LinkId, MeterChange, PPQ, TakeGroupId};
	use cadenza_model::{
		Arpeggiator, Clip, ClipContent, Device, Marker, Note, NoteValuePoint, Take,
	};

	const BAR: i64 = 4 * PPQ;

	fn line(bars: i64, period: i64) -> Track {
		let notes = (0..bars).flat_map(|bar| {
			[60, 64, 69, 67]
				.into_iter()
				.enumerate()
				.map(move |(i, pitch)| {
					Note::new(
						pitch + (bar % period) as u8,
						Tick(bar * BAR + i as i64 * PPQ),
						Tick(360),
						if i == 0 { 0.8 } else { 0.5 },
					)
				})
		});
		let mut t = Track::new("Keys", TrackKind::Instrument);
		t.clips
			.push(Clip::midi("Line", Tick::ZERO, Tick(bars * BAR)).with_notes(notes));
		t
	}

	fn notes(t: &mut Track) -> &mut [Note] {
		let ClipContent::Midi { notes, .. } = &mut t.clips[0].content else {
			unreachable!()
		};
		notes
	}

	#[test]
	fn finds_two_bar_phrases_in_one_clip_with_absolute_song_positions() {
		let mut p = Project::new("Hook");
		p.tracks.push(line(14, 2));
		p.markers.push(Marker::new(Tick(8 * BAR), "Verse"));
		let report = inspect(&p, Tick(1), Tick(14 * BAR - 1));
		assert_eq!(
			(
				report.full_bars,
				report.tracks_analyzed,
				report.notes_analyzed
			),
			(12, 1, 48)
		);
		assert_eq!(report.findings.len(), 1);
		let f = &report.findings[0];
		assert_eq!(f.track_id, p.tracks[0].id);
		assert_eq!((f.start_beat, f.end_beat), (4., 52.));
		assert_eq!((f.phrase_bars, f.repetitions), (Some(2), Some(6)));
		assert_eq!(f.notes_per_bar, [4, 4]);
		assert_eq!(f.velocity_range, [64, 102]);
		assert!(f.suggestion.contains("beat 44.00") && f.suggestion.contains("beat 32.00"));
		assert_eq!(
			serde_json::to_value(f).unwrap()["kind"],
			"exact_phrase_repeat"
		);
	}

	#[test]
	fn exact_comparison_observes_one_tick_and_sub_midi_velocity_differences() {
		let mut p = Project::new("Variation");
		p.tracks.push(line(8, 1));
		for edit in 0..4 {
			let mut part = p.clone();
			let n = &mut notes(&mut part.tracks[0])[16];
			match edit {
				0 => n.start.0 += 1,
				1 => n.length.0 += 1,
				2 => n.velocity += 0.00001,
				_ => n.pressure.push(NoteValuePoint {
					tick: Tick(10),
					value: 0.35,
				}),
			}
			assert!(
				inspect(&part, Tick::ZERO, part.end_tick())
					.findings
					.is_empty()
			);
		}
	}

	#[test]
	fn linked_three_four_clips_exclude_hidden_notes_muted_layers_and_inactive_takes() {
		let mut p = Project::new("Waltz");
		p.time_signature_changes.push(MeterChange {
			bar: 1,
			numerator: 3,
			denominator: 4,
		});
		let mut t = line(1, 1);
		let mut pattern = t.clips.pop().unwrap();
		pattern.length = Tick(3 * PPQ); // The fourth onset is hidden in every instance.
		pattern.link = Some(LinkId::new());
		for bar in 0..8 {
			t.clips.push(Clip {
				id: ClipId::new(),
				start: Tick(BAR + bar * 3 * PPQ),
				..pattern.clone()
			});
		}
		let extra = Clip::midi("Layer", Tick(BAR + 100), Tick(3 * PPQ)).with_notes([Note::new(
			72,
			Tick::ZERO,
			Tick(360),
			0.9,
		)]);
		t.clips.push(Clip {
			muted: true,
			..extra.clone()
		});
		t.clips.push(Clip {
			id: ClipId::new(),
			take: Some(Take {
				group: TakeGroupId::new(),
				lane: 1,
				active: false,
			}),
			..extra
		});
		t.clips.sort_by_key(|c| (c.start, c.id));
		p.tracks.push(t);
		let report = inspect(&p, Tick::ZERO, p.end_tick());
		assert_eq!(report.notes_analyzed, 24);
		let f = &report.findings[0];
		assert_eq!((f.start_beat, f.end_beat, f.bars), (4., 28., 8));
		assert!(f.suggestion.contains("Unlink"));
	}

	#[test]
	fn density_and_velocity_need_sustained_evidence_away_from_sequenced_parts() {
		let mut p = Project::new("Verse");
		let mut lead = line(8, 8);
		for n in notes(&mut lead) {
			n.velocity = 0.6;
		}
		let id = lead.id;
		p.tracks.push(lead);
		for name in ["Kick", "808", "Arp", "Snare", "Perc", "Ostinato"] {
			let mut t = line(8, 1);
			t.name = name.into();
			p.tracks.push(t);
		}
		let mut printed = line(8, 1);
		printed.clips[0] =
			Clip::midi("Printed", Tick::ZERO, Tick(8 * BAR)).with_notes((0..128).map(|i| {
				Note::new(
					[60, 64, 67, 72][i % 4],
					Tick(i as i64 * PPQ / 4),
					Tick(180),
					0.7,
				)
			}));
		p.tracks.push(printed);
		let mut kit = line(8, 1);
		kit.instrument = Some(Device::builtin("drum_designer", "Kit"));
		let mut arp = line(8, 1);
		arp.arpeggiator = Some(Box::new(Arpeggiator::default()));
		let mut folder = Track::new("Group", TrackKind::Folder);
		folder.channel.mute = true;
		let mut muted = line(8, 1);
		muted.folder = Some(folder.id);
		p.tracks.extend([kit, arp, folder, muted]);
		let report = inspect(&p, Tick::ZERO, p.end_tick());
		assert_eq!(report.findings.len(), 1);
		let f = &report.findings[0];
		assert_eq!(f.track_id, id);
		assert_eq!(f.kind, ArrangementFindingKind::FlatVelocityAndDensity);
		assert_eq!(f.velocity_range, [76, 76]);
		assert!(f.repetitions.is_none());
		notes(&mut p.tracks[0])[8].velocity = 0.8;
		assert!(inspect(&p, Tick::ZERO, p.end_tick()).findings.is_empty());
	}

	#[test]
	fn bounds_long_projects_prioritizes_long_runs_and_respects_bus_solo() {
		let mut p = Project::new("Many layers");
		p.tracks.extend((0..8).map(|i| line(8 + i, 1)));
		let report = inspect(&p, Tick::ZERO, Tick(i64::MAX));
		assert!(report.truncated);
		assert_eq!(
			(report.full_bars, report.findings.len()),
			(MAX_BARS, MAX_FINDINGS)
		);
		assert_eq!(report.findings[0].bars, 15);
		let mut bus = Track::new("Solo", TrackKind::Bus);
		bus.channel.solo = true;
		p.tracks[0].channel.output = Output::Bus(bus.id);
		p.tracks.push(bus);
		let selected = inspect(&p, Tick::ZERO, p.end_tick());
		assert_eq!(selected.findings.len(), 1);
		assert_eq!(selected.findings[0].track_id, p.tracks[0].id);
		assert!(!selected.truncated);
	}
}
