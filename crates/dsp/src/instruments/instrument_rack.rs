//! Four fixed, parallel voices. No registry lookup, arbitrary plug-ins, nesting,
//! or feedback path. Each voice owns its MIDI routing and channel strip. Mute
//! and solo are faders so the pedal, note tails and round robins keep running.

use super::voice_readings::{self, HeldNotes};
use super::{drum_designer, electric_piano, hybrid_synth, sampler};
use crate::effects::{chorus::Chorus, saturator::Saturator};
use crate::processor::{
	DeviceInfo, DeviceRole, MidiEvent, NoteExpressionKind, ParamInfo, Processor, Transport, cc,
	readings,
};
use crate::sample::Zone;
use crate::util::envelope::Adsr;
use crate::util::expression::Expression;
use crate::util::smoother::Smoother;
use crate::util::svf::{Svf, SvfCoeffs};
use crate::util::{ParamValues, db_to_gain, event_spans};

const SAMPLE: usize = 2;
const DRUM: usize = 3;
const CHILDREN: [&DeviceInfo; 4] = [
	&hybrid_synth::INFO,
	&electric_piano::INFO,
	&sampler::INFO,
	&drum_designer::INFO,
];
const PREFIX: [&str; 4] = ["synth_", "ep_", "sample_", "drum_"];
const LABEL: [&str; 4] = ["Synth ", "EP ", "Sample ", "Drum "];

const LEVEL: usize = 0;
const PAN: usize = 1;
const MUTE: usize = 2;
const SOLO: usize = 3;
const SHIFT: usize = 4;
const FINE: usize = 5;
const KEY_LOW: usize = 6;
const KEY_HIGH: usize = 7;
const VEL_LOW: usize = 8;
const VEL_HIGH: usize = 9;
const ATTACK: usize = 10;
const RELEASE: usize = 11;
const HP: usize = 12;
const LP: usize = 13;
const DRIVE: usize = 14;
const CHORUS: usize = 15;
const WIDTH: usize = 16;
const LONGEST: f32 = 8_000.0;

#[rustfmt::skip]
const STRIP: [ParamInfo; 17] = [
	ParamInfo::new("level", "Level", -60.0, 6.0, -6.0, "dB", "Layer fader after the voice, filters and inserts."),
	ParamInfo::new("pan", "Pan", -1.0, 1.0, 0.0, "", "Stereo balance from hard left (-1) to hard right (1)."),
	ParamInfo::new("mute", "Mute", 0.0, 1.0, 0.0, "", "1 silences the layer, even in solo. Held notes keep playing behind the fader."),
	ParamInfo::new("solo", "Solo", 0.0, 1.0, 0.0, "", "1 solos this layer. Several layers can be soloed together."),
	ParamInfo::new("shift", "Layer Transpose", -24.0, 24.0, 0.0, "semitones", "Shift new notes by whole semitones after the split. Remaps pads too. Out-of-range notes are skipped."),
	ParamInfo::new("fine", "Fine", -100.0, 100.0, 0.0, "cents", "Fine tuning added to per-key pitch curves or to the drum kit tuning."),
	ParamInfo::new("key_low", "Low Key", 0.0, 127.0, 0.0, "MIDI", "Lowest incoming note to play, inclusive. Above High Key disables new notes."),
	ParamInfo::new("key_high", "High Key", 0.0, 127.0, 127.0, "MIDI", "Highest incoming note to play, inclusive, before transposition."),
	ParamInfo::new("vel_low", "Low Velocity", 0.0, 1.0, 0.0, "", "Lowest velocity to play, inclusive. Zero velocity always releases."),
	ParamInfo::new("vel_high", "High Velocity", 0.0, 1.0, 1.0, "", "Highest velocity to play, inclusive. Use with Low Velocity for dynamic layers."),
	ParamInfo::new("bus_attack", "Layer Attack", 0.0, 4_000.0, 0.0, "ms", "Fade in the whole layer from the first held key. Individual notes keep their own envelopes."),
	ParamInfo::new("bus_release", "Layer Release", 1.0, LONGEST, LONGEST, "ms", "Fade out after the last key and pedal lift. Maximum with zero Layer Attack leaves the voice envelope alone."),
	ParamInfo::new("bus_hp", "Low Cut", 20.0, 4_000.0, 20.0, "Hz", "High-pass before saturation. Minimum bypasses it."),
	ParamInfo::new("bus_lp", "High Cut", 40.0, 20_000.0, 20_000.0, "Hz", "Low-pass before saturation. Maximum bypasses it."),
	ParamInfo::new("bus_drive", "Drive", 0.0, 100.0, 0.0, "%", "Parallel tape saturation, with antialiasing and drive compensation."),
	ParamInfo::new("bus_chorus", "Chorus", 0.0, 100.0, 0.0, "%", "Stereo chorus wet mix. Keep this low on the sub and kick."),
	ParamInfo::new("bus_width", "Layer Width", 0.0, 200.0, 100.0, "%", "Stereo side level after chorus. 0 folds to mono, 100 preserves the original image."),
];

const GAIN: ParamInfo = ParamInfo::new(
	"gain",
	"Rack Gain",
	-60.0,
	12.0,
	-3.0,
	"dB",
	"Level of all layers before the soft peak ceiling. Use track inserts for shared effects.",
);

// Stable automation/preset codes, independent of how many new params each child
// appends. Each layer owns 128 numbers (1-based), with 32 reserved for its strip.
// The order within each bank, like the child param indices, is append-only.
const BANK: usize = 128;
const CHILD_OFFSET: usize = 32;
const MAX_TARGET: f32 = (BANK * CHILDREN.len()) as f32;
const TARGET_HELP: &str = "0 off, otherwise choose a layer control by rack macro target code. Reserved codes are inactive.";
const MIN_HELP: &str = "Offset at macro 0, as a signed percentage of the destination's full range.";
const MAX_HELP: &str = "Offset at macro 100, as a signed percentage of the destination's full range. Use a smaller value than Min to reverse the mapping.";
const MACRO_SIZE: usize = 7;

#[rustfmt::skip]
macro_rules! knob {
	($n:literal) => {[
		ParamInfo::new(concat!("macro", $n), concat!("Macro ", $n), 0.0, 100.0, 0.0, "%", "Moves two destinations between signed offsets. Offsets add to the manual settings and are limited to each parameter range."),
		ParamInfo::new(concat!("macro", $n, "_target"), concat!("Macro ", $n, " Target A"), 0.0, MAX_TARGET, 0.0, "", TARGET_HELP),
		ParamInfo::new(concat!("macro", $n, "_min"), concat!("Macro ", $n, " Min A"), -100.0, 100.0, 0.0, "%", MIN_HELP),
		ParamInfo::new(concat!("macro", $n, "_max"), concat!("Macro ", $n, " Max A"), -100.0, 100.0, 10.0, "%", MAX_HELP),
		ParamInfo::new(concat!("macro", $n, "_target2"), concat!("Macro ", $n, " Target B"), 0.0, MAX_TARGET, 0.0, "", TARGET_HELP),
		ParamInfo::new(concat!("macro", $n, "_min2"), concat!("Macro ", $n, " Min B"), -100.0, 100.0, 0.0, "%", MIN_HELP),
		ParamInfo::new(concat!("macro", $n, "_max2"), concat!("Macro ", $n, " Max B"), -100.0, 100.0, 10.0, "%", MAX_HELP),
	]};
}
const MACROS: [[ParamInfo; MACRO_SIZE]; 4] = [knob!("1"), knob!("2"), knob!("3"), knob!("4")];

const fn start(layer: usize) -> usize {
	let mut n = 1 + MACROS.len() * MACRO_SIZE;
	let mut i = 0;
	while i < layer {
		n += STRIP.len() + CHILDREN[i].params.len();
		i += 1;
	}
	n
}
const N_PARAMS: usize = start(CHILDREN.len());

// Compile the same ParamInfo as the original instruments, only prefixing the
// id and label. No duplicated defaults/ranges and no strings built at runtime.
#[derive(Clone, Copy)]
struct Text {
	bytes: [u8; 64],
	len: usize,
}

impl Text {
	const EMPTY: Self = Self {
		bytes: [0; 64],
		len: 0,
	};

	const fn join(prefix: &str, suffix: &str) -> Self {
		let mut out = Self::EMPTY;
		let a = prefix.len();
		out.len = a + suffix.len();
		let (first, rest) = out.bytes.split_at_mut(a);
		first.copy_from_slice(prefix.as_bytes());
		rest.split_at_mut(suffix.len())
			.0
			.copy_from_slice(suffix.as_bytes());
		out
	}

	const fn get(&'static self) -> &'static str {
		match str::from_utf8(self.bytes.split_at(self.len).0) {
			Ok(s) => s,
			Err(_) => panic!("invalid rack label"),
		}
	}
}

const fn original(layer: usize, slot: usize) -> ParamInfo {
	if slot >= STRIP.len() {
		return CHILDREN[layer].params[slot - STRIP.len()];
	}
	let mut p = STRIP[slot];
	if slot == LEVEL {
		p.default = [-4.0, -11.0, -12.0, -6.0][layer];
	}
	if layer == DRUM && slot == MUTE {
		p.default = 1.0;
	}
	p
}

static TEXT: [(Text, Text); N_PARAMS] = {
	let mut result = [(Text::EMPTY, Text::EMPTY); N_PARAMS];
	let mut layer = 0;
	while layer < CHILDREN.len() {
		assert!(STRIP.len() <= CHILD_OFFSET);
		assert!(CHILDREN[layer].params.len() <= BANK - CHILD_OFFSET);
		let mut i = start(layer);
		while i < start(layer + 1) {
			let p = original(layer, i - start(layer));
			result[i] = (
				Text::join(PREFIX[layer], p.id),
				Text::join(LABEL[layer], p.name),
			);
			i += 1;
		}
		layer += 1;
	}
	result
};

static PARAMS: [ParamInfo; N_PARAMS] = {
	let mut result = [GAIN; N_PARAMS];
	let mut i = 1;
	while i < start(0) {
		result[i] = MACROS[(i - 1) / MACRO_SIZE][(i - 1) % MACRO_SIZE];
		i += 1;
	}
	let mut layer = 0;
	while layer < CHILDREN.len() {
		while i < start(layer + 1) {
			let p = original(layer, i - start(layer));
			result[i] = ParamInfo {
				id: TEXT[i].0.get(),
				name: TEXT[i].1.get(),
				..p
			};
			i += 1;
		}
		layer += 1;
	}
	result
};

pub static INFO: DeviceInfo = DeviceInfo {
	id: "instrument_rack",
	name: "Instrument Rack",
	role: DeviceRole::Instrument,
	description: "One MIDI part plays four parallel layers. Hybrid Synth (synth_), Electric Piano (ep_), \
		Sampler with editable zones (sample_) and Drum Designer (drum_, muted by default). \
		Set each layer's key and velocity splits, shift, fine tuning, level, pan, filters, drive and \
		chorus independently. Four macros each add two ranged offsets. Use track inserts for shared \
		effects. Try Room Keys for pedal resonance, Layer Bass for mono sub or Organic Drums for GM drums.",
	params: &PARAMS,
};

fn target_index(code: usize) -> Option<usize> {
	let code = code.checked_sub(1)?;
	let (layer, slot) = (code / BANK, code % BANK);
	let child = CHILDREN.get(layer)?;
	let index = if slot < STRIP.len() {
		slot
	} else if (CHILD_OFFSET..CHILD_OFFSET + child.params.len()).contains(&slot) {
		STRIP.len() + slot - CHILD_OFFSET
	} else {
		return None;
	};
	Some(start(layer) + index)
}

/// Assignable target codes and the rack parameter they control. Code 0 is Off.
/// No macro can target another macro or change the assignment graph.
pub fn macro_targets() -> impl Iterator<Item = (usize, &'static ParamInfo)> {
	(1..=BANK * CHILDREN.len()).filter_map(|code| target_index(code).map(|i| (code, &PARAMS[i])))
}

// Presets spell destinations by name. Resolve to the same stable codes as the
// editor at compile time. Never store a combined DeviceInfo index in a preset.
pub(crate) const fn macro_code(id: &str) -> f32 {
	let mut layer = 0;
	while layer < CHILDREN.len() {
		let mut i = start(layer);
		while i < start(layer + 1) {
			let candidate = PARAMS[i].id.as_bytes();
			if candidate.len() == id.len() {
				let mut j = 0;
				while j < candidate.len() && candidate[j] == id.as_bytes()[j] {
					j += 1;
				}
				if j == candidate.len() {
					let slot = i - start(layer);
					let offset = if slot < STRIP.len() {
						slot
					} else {
						CHILD_OFFSET + slot - STRIP.len()
					};
					return (1 + layer * BANK + offset) as f32;
				}
			}
			i += 1;
		}
		layer += 1;
	}
	panic!("unknown target in rack preset")
}

// Split selection happens on note-on only. The table maps the input key to
// the key the child actually received, *including* across blocks and edits.
const NONE: u8 = u8::MAX;
const BATCH: usize = 256;

struct Router {
	mapped: [u8; 128],
	expr: Expression,
	fine: f32,
}

impl Default for Router {
	fn default() -> Self {
		Self {
			mapped: [NONE; 128],
			expr: Expression::default(),
			fine: 0.0,
		}
	}
}

impl Router {
	fn bend(&self, source: u8, pitch: u8, offset: u32) -> MidiEvent {
		MidiEvent::NoteBend {
			offset,
			pitch,
			semitones: (self.expr.note_bend(source) + self.fine).clamp(-48.0, 48.0),
		}
	}

	// At most five events from one input: old off, three curves, new on.
	fn route(
		&mut self,
		ev: MidiEvent,
		strip: &[f32],
		drums: bool,
		mut send: impl FnMut(MidiEvent),
	) {
		let offset = ev.offset();
		self.expr.apply(&ev);
		match ev {
			MidiEvent::NoteOn {
				pitch, velocity, ..
			} if velocity > 0.0 => {
				let source = pitch.min(127);
				let shifted = i16::from(source) + strip[SHIFT].round() as i16;
				let accepted = (strip[KEY_LOW].round()..=strip[KEY_HIGH].round())
					.contains(&f32::from(source))
					&& (strip[VEL_LOW]..=strip[VEL_HIGH]).contains(&velocity)
					&& (0..=127).contains(&shifted);
				let next = if accepted { shifted as u8 } else { NONE };
				let old = self.mapped[source as usize];
				if old != NONE && old != next {
					send(MidiEvent::NoteOff { offset, pitch: old });
				}
				self.mapped[source as usize] = NONE;
				if next == NONE {
					return;
				}
				// A transpose edit can put two distinct input keys on one child
				// key. It retriggers and belongs to the newer one from now on.
				if let Some(other) = self.mapped.iter().position(|&p| p == next) {
					self.mapped[other] = NONE;
				}
				self.mapped[source as usize] = next;
				if !drums {
					// Curves may precede the note (even in a previous block).
					// Re-emit at the selected pitch only after the split is known.
					send(self.bend(source, next, offset));
					for (kind, value) in [
						(
							NoteExpressionKind::Pressure,
							self.expr.note_pressure(source),
						),
						(NoteExpressionKind::Timbre, self.expr.note_timbre(source)),
					] {
						send(MidiEvent::NoteExpression {
							offset,
							pitch: next,
							kind,
							value,
						});
					}
				}
				send(MidiEvent::NoteOn {
					offset,
					pitch: next,
					velocity,
				});
			}
			MidiEvent::NoteOn { pitch, .. } | MidiEvent::NoteOff { pitch, .. } => {
				let key = std::mem::replace(&mut self.mapped[pitch.min(127) as usize], NONE);
				if key != NONE {
					send(MidiEvent::NoteOff { offset, pitch: key });
				}
			}
			MidiEvent::NoteBend { pitch, .. } => {
				let key = self.mapped[pitch.min(127) as usize];
				if key != NONE && !drums {
					send(self.bend(pitch, key, offset));
				}
			}
			MidiEvent::NoteExpression {
				pitch, kind, value, ..
			} => {
				let key = self.mapped[pitch.min(127) as usize];
				if key != NONE && !drums {
					send(MidiEvent::NoteExpression {
						offset,
						pitch: key,
						kind,
						value,
					});
				}
			}
			MidiEvent::AllNotesOff { .. }
			| MidiEvent::ControlChange {
				controller: cc::ALL_NOTES_OFF | cc::ALL_SOUND_OFF,
				..
			} => {
				self.mapped.fill(NONE);
				self.expr = Expression::default();
				send(MidiEvent::AllNotesOff { offset });
				// Voices supporting an immediate sound cut also need CC120.
				if matches!(
					ev,
					MidiEvent::ControlChange {
						controller: cc::ALL_SOUND_OFF,
						..
					}
				) {
					send(ev);
				}
			}
			_ => send(ev),
		}
	}
}

// An optional layer-wide AR gate in addition to the child voice envelopes.
// Its last-key release follows the sustain pedal and ignores unmapped keys.
struct Gate {
	held: HeldNotes,
	pedal: bool,
	env: Adsr,
	wet: Smoother,
}

impl Default for Gate {
	fn default() -> Self {
		Self {
			held: HeldNotes::default(),
			pedal: false,
			env: Adsr::default(),
			wet: Smoother::new(0.0),
		}
	}
}

impl Gate {
	fn process(&mut self, left: &mut [f32], right: &mut [f32], events: &[MidiEvent]) {
		for (start, end, ev) in event_spans(left.len(), events) {
			for (l, r) in left[start..end].iter_mut().zip(&mut right[start..end]) {
				let g = 1.0 + self.wet.tick() * (self.env.tick() - 1.0);
				*l *= g;
				*r *= g;
			}
			let Some(ev) = ev else { continue };
			let held = self.held.any();
			self.held.apply(ev);
			match *ev {
				MidiEvent::NoteOn { .. } if !held => self.env.gate_on(),
				MidiEvent::ControlChange {
					controller: cc::SUSTAIN,
					value,
					..
				} => self.pedal = value >= 0.5,
				MidiEvent::ControlChange {
					controller: cc::RESET_ALL_CONTROLLERS,
					..
				}
				| MidiEvent::AllNotesOff { .. } => self.pedal = false,
				MidiEvent::NoteOff { .. } => {}
				_ => continue,
			}
			if !self.held.any() && !self.pedal {
				self.env.gate_off();
			}
		}
	}
}

struct Cut {
	filters: [Svf; 2],
	cutoff: Smoother,
	mix: Smoother,
	coeffs: SvfCoeffs,
	hz: f32,
}

impl Cut {
	fn new(hz: f32) -> Self {
		Self {
			filters: [Svf::default(); 2],
			cutoff: Smoother::new(hz),
			mix: Smoother::new(0.0),
			coeffs: SvfCoeffs::default(),
			hz: 0.0,
		}
	}

	fn target(&mut self, hz: f32, off: f32) {
		self.cutoff.set_target(hz);
		self.mix.set_target(if hz == off { 0.0 } else { 1.0 });
	}

	fn reset(&mut self, sr: f32) {
		self.cutoff.prepare(sr, 12.0);
		self.mix.prepare(sr, 5.0);
		self.filters = [Svf::default(); 2];
		self.hz = 0.0;
	}

	fn process(&mut self, left: &mut [f32], right: &mut [f32], sr: f32, high_pass: bool) {
		if self.mix.value() == 0.0 && self.mix.is_settled() {
			return;
		}
		for (l, r) in left.iter_mut().zip(right) {
			let cutoff = self.cutoff.tick();
			if self.hz != cutoff {
				self.hz = cutoff;
				self.coeffs = SvfCoeffs::new(cutoff, 0.3, sr);
			}
			let wet = self.mix.tick();
			for (filter, x) in self.filters.iter_mut().zip([l, r]) {
				let band = filter.process(&self.coeffs, *x);
				let y = if high_pass { band.high } else { band.low };
				*x += wet * (y - *x);
			}
		}
		if self.mix.value() == 0.0 && self.mix.is_settled() {
			self.filters = [Svf::default(); 2];
		}
	}
}

// Reuse the built-in anti-aliased saturator and stereo chorus, including
// their mix smoothers. An unused insert costs no per-sample work.
struct Insert<P> {
	processor: P,
	mix: usize,
	active: bool,
}

impl<P: Processor> Insert<P> {
	fn new(mut processor: P) -> Self {
		let mix = processor.info().param_index("mix").unwrap();
		processor.set_param(mix, 0.0);
		Self {
			processor,
			mix,
			active: false,
		}
	}

	fn set(&mut self, amount: f32) {
		self.processor.set_param(self.mix, amount);
		// Once engaged, keep running through automation down to dry, so
		// bringing the effect back cannot resurrect an old delay line.
		self.active |= amount > 0.0;
	}

	fn reset(&mut self, amount: f32) {
		self.active = amount > 0.0;
		self.processor.reset();
	}

	fn process(&mut self, left: &mut [f32], right: &mut [f32], transport: &Transport) {
		if self.active {
			self.processor.process(left, right, &[], transport);
		}
	}
}

struct Layer {
	voice: Box<dyn Processor>,
	router: Router,
	gate: Gate,
	hp: Cut,
	lp: Cut,
	drive: Insert<Saturator>,
	chorus: Insert<Chorus>,
	width: Smoother,
	gain_l: Smoother,
	gain_r: Smoother,
	peak: f32,
	sr: f32,
}

impl Layer {
	fn new(voice: impl Processor + 'static) -> Self {
		let mut drive = Saturator::new();
		drive.set_param(drive.info().param_index("drive").unwrap(), 14.0);
		Self {
			voice: Box::new(voice),
			router: Router::default(),
			gate: Gate::default(),
			hp: Cut::new(STRIP[HP].default),
			lp: Cut::new(STRIP[LP].default),
			drive: Insert::new(drive),
			chorus: Insert::new(Chorus::new()),
			width: Smoother::new(1.0),
			gain_l: Smoother::new(0.0),
			gain_r: Smoother::new(0.0),
			peak: 0.0,
			sr: 48_000.0,
		}
	}

	fn prepare(&mut self, sr: f32, block: usize) {
		self.sr = sr;
		self.voice.prepare(sr, block);
		self.drive.processor.prepare(sr, block);
		self.chorus.processor.prepare(sr, block);
	}

	fn configure(&mut self, p: &[f32], solo: bool) {
		let audible = p[MUTE] < 0.5 && (!solo || p[SOLO] >= 0.5);
		let level = if audible { db_to_gain(p[LEVEL]) } else { 0.0 };
		self.gain_l.set_target(level * (1.0 - p[PAN].max(0.0)));
		self.gain_r.set_target(level * (1.0 + p[PAN].min(0.0)));
		self.width.set_target(p[WIDTH] * 0.01);
		self.hp.target(p[HP], STRIP[HP].default);
		self.lp.target(p[LP], STRIP[LP].default);
		self.drive.set(p[DRIVE]);
		self.chorus.set(p[CHORUS]);
		self.gate.env.set_params(p[ATTACK], 1.0, 1.0, p[RELEASE]);
		self.gate
			.wet
			.set_target(if p[ATTACK] > 0.0 || p[RELEASE] < LONGEST {
				1.0
			} else {
				0.0
			});
	}

	fn reset(&mut self, p: &[f32]) {
		self.voice.reset();
		self.router = Router::default();
		self.gate.held.clear();
		self.gate.pedal = false;
		self.gate.env.set_sample_rate(self.sr);
		self.gate.env.set_params(p[ATTACK], 1.0, 1.0, p[RELEASE]);
		self.gate.env.reset();
		self.gate.wet.prepare(self.sr, 5.0);
		self.hp.reset(self.sr);
		self.lp.reset(self.sr);
		self.drive.reset(p[DRIVE]);
		self.chorus.reset(p[CHORUS]);
		self.width.prepare(self.sr, 8.0);
		self.gain_l.prepare(self.sr, 4.0);
		self.gain_r.prepare(self.sr, 4.0);
		self.peak = 0.0;
	}

	fn render(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		events: &[MidiEvent],
		transport: &Transport,
	) {
		self.voice.process(left, right, events, transport);
		self.gate.process(left, right, events);
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		events: &[MidiEvent],
		transport: &Transport,
		strip: &[f32],
		drums: bool,
	) {
		let mut batch = [MidiEvent::AllNotesOff { offset: 0 }; BATCH];
		let mut n = 0;
		// Retune held keys without starting new notes or cancelling MPE.
		let fine = strip[FINE] * 0.01;
		if !drums && fine != self.router.fine {
			self.router.fine = fine;
			for (source, &pitch) in self.router.mapped.iter().enumerate() {
				if pitch != NONE {
					batch[n] = self.router.bend(source as u8, pitch, 0);
					n += 1;
				}
			}
		}
		let mut base = 0;
		for &event in events {
			let at = (event.offset() as usize).min(left.len()).max(base);
			if n + 5 > batch.len() {
				// A burst is unbounded, even at a single offset. The fixed four
				// built-ins apply events at the end of a span, including an
				// empty span, so no overflow policy has to drop note-offs.
				self.render(
					&mut left[base..at],
					&mut right[base..at],
					&batch[..n],
					transport,
				);
				n = 0;
				base = at;
			}
			self.router.route(
				event.with_offset((at - base) as u32),
				strip,
				drums,
				|mapped| {
					batch[n] = mapped;
					n += 1;
				},
			);
		}
		self.render(
			&mut left[base..],
			&mut right[base..],
			&batch[..n],
			transport,
		);
		self.hp.process(left, right, self.sr, true);
		self.lp.process(left, right, self.sr, false);
		self.drive.process(left, right, transport);
		self.chorus.process(left, right, transport);
	}

	fn mix(&mut self, left: &mut [f32], right: &mut [f32], a: &[f32], b: &[f32]) {
		self.peak = 0.0;
		for (((l, r), &a), &b) in left.iter_mut().zip(right).zip(a).zip(b) {
			let side_change = (a - b) * 0.5 * (self.width.tick() - 1.0);
			let a = (a + side_change) * self.gain_l.tick();
			let b = (b - side_change) * self.gain_r.tick();
			*l += a;
			*r += b;
			self.peak = self.peak.max(a.abs()).max(b.abs());
		}
	}
}

pub struct InstrumentRack {
	params: ParamValues<N_PARAMS>,
	applied: [f32; N_PARAMS],
	dirty: bool,
	layers: [Layer; 4],
	left: Vec<f32>,
	right: Vec<f32>,
	gain: Smoother,
	held: HeldNotes,
	first_block: bool,
}

impl Default for InstrumentRack {
	fn default() -> Self {
		Self::new()
	}
}

impl InstrumentRack {
	pub fn new() -> Self {
		Self {
			params: ParamValues::new(&INFO),
			applied: [f32::NAN; N_PARAMS],
			dirty: true,
			layers: [
				Layer::new(hybrid_synth::HybridSynth::new()),
				Layer::new(electric_piano::ElectricPiano::new()),
				Layer::new(sampler::Sampler::new()),
				Layer::new(drum_designer::DrumDesigner::new()),
			],
			left: Vec::new(),
			right: Vec::new(),
			gain: Smoother::new(db_to_gain(GAIN.default)),
			held: HeldNotes::default(),
			first_block: true,
		}
	}

	// Rebuild from the manual values, never from last block's destinations.
	// Combining the offsets before clamping makes multiple routes independent
	// of set_param order. Changing target restores the previous one.
	fn update(&mut self) {
		if !self.dirty {
			return;
		}
		let mut p = *self.params.values();
		for knob in self.params.values()[1..start(0)]
			.as_chunks::<MACRO_SIZE>()
			.0
		{
			let amount = knob[0] * 0.01;
			for route in knob[1..].as_chunks::<3>().0 {
				if let Some(i) = target_index(route[0].round() as usize) {
					let offset = route[1] + (route[2] - route[1]) * amount;
					p[i] += 0.01 * offset * (PARAMS[i].max - PARAMS[i].min);
				}
			}
		}
		for (value, param) in p.iter_mut().zip(&PARAMS) {
			*value = value.clamp(param.min, param.max);
		}
		self.gain.set_target(db_to_gain(p[0]));
		let solo = (0..self.layers.len()).any(|layer| p[start(layer) + SOLO] >= 0.5);
		for (i, layer) in self.layers.iter_mut().enumerate() {
			let at = start(i);
			layer.configure(&p[at..], solo);
			for (child, param) in CHILDREN[i].params.iter().enumerate() {
				let index = at + STRIP.len() + child;
				if i == DRUM && param.id == "tune" {
					p[index] = (p[index] + 0.01 * p[at + FINE]).clamp(param.min, param.max);
				}
				if p[index] != self.applied[index] {
					layer.voice.set_param(child, p[index]);
				}
			}
		}
		self.applied = p;
		self.dirty = false;
	}
}

// Linear at normal levels. Above the knee a continuous slope tends to zero
// at 0.82 full scale, without introducing lookahead or hard clipping.
#[inline]
fn ceiling(x: f32) -> f32 {
	let excess = x.abs() - 0.62;
	if excess <= 0.0 {
		x
	} else {
		(0.62 + 0.2 * (excess / (0.2 + excess))).copysign(x)
	}
}

impl Processor for InstrumentRack {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, max_block: usize) {
		let sr = sample_rate.max(100.0);
		self.left.resize(max_block, 0.0);
		self.right.resize(max_block, 0.0);
		self.gain.prepare(sr, 8.0);
		for layer in &mut self.layers {
			layer.prepare(sr, max_block);
		}
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		if self.params.set(&INFO, index, value).is_some() {
			self.dirty = true;
		}
	}

	fn set_zones(&mut self, zones: Vec<Zone>) -> bool {
		let ok = self.layers[SAMPLE].voice.set_zones(zones);
		self.reset();
		ok
	}

	fn reset(&mut self) {
		self.update();
		for (i, layer) in self.layers.iter_mut().enumerate() {
			layer.reset(&self.applied[start(i)..]);
		}
		self.gain.snap();
		self.held.clear();
		self.first_block = true;
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		events: &[MidiEvent],
		transport: &Transport,
	) {
		// Presets can be configured immediately after prepare. A muted layer
		// must be silent from frame zero, even without an explicit host reset.
		if self.dirty && self.first_block {
			self.reset();
		} else {
			self.update();
		}
		self.first_block = false;
		for ev in events {
			self.held.apply(ev);
			if matches!(
				ev,
				MidiEvent::ControlChange {
					controller: cc::ALL_NOTES_OFF | cc::ALL_SOUND_OFF,
					..
				}
			) {
				self.held.clear();
			}
		}
		left.fill(0.0);
		right.fill(0.0);
		let n = left.len().min(right.len());
		let (a, b) = (&mut self.left[..n], &mut self.right[..n]);
		for (i, layer) in self.layers.iter_mut().enumerate() {
			a.fill(0.0);
			b.fill(0.0);
			layer.process(
				a,
				b,
				events,
				transport,
				&self.applied[start(i)..],
				i == DRUM,
			);
			layer.mix(left, right, a, b);
		}
		for (l, r) in left.iter_mut().zip(right) {
			let g = self.gain.tick();
			*l = ceiling(*l * g);
			*r = ceiling(*r * g);
		}
	}

	fn tail_seconds(&self) -> f32 {
		// Parallel paths overlap. Allow the last filter/chorus/DC blocker
		// to die away after the longest child release.
		self.layers
			.iter()
			.map(|l| l.voice.tail_seconds())
			.fold(0.0, f32::max)
			+ 0.25
	}

	fn readings(&self, out: &mut [f32]) -> usize {
		if out.len() < readings::VOICES_END {
			return 0;
		}
		out[..readings::HELD_NOTES_START].fill(0.0);
		for (peak, layer) in out.iter_mut().zip(&self.layers) {
			*peak = layer.peak;
		}
		// The sample editor needs the sampler's original zone and playhead
		// records, while the keyboard should show the untransposed input.
		let mut sample = [0.0; readings::MAX];
		let n = self.layers[SAMPLE].voice.readings(&mut sample);
		let mut voices = voice_readings::NewestVoices::default();
		for (i, voice) in voice_readings::decode_voices(&sample[..n]).enumerate() {
			voices.offer((readings::MAX_VOICES - i) as u64, voice);
		}
		voice_readings::write(out, &self.held, &voices)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{LoopMode, SampleBuffer};

	const SR: f32 = 48_000.;
	const N: usize = 512;

	fn on(pitch: u8, velocity: f32) -> MidiEvent {
		MidiEvent::NoteOn {
			offset: 0,
			pitch,
			velocity,
		}
	}

	fn off(pitch: u8) -> MidiEvent {
		MidiEvent::NoteOff { offset: 0, pitch }
	}

	fn control(controller: u8, value: f32) -> MidiEvent {
		MidiEvent::ControlChange {
			offset: 0,
			controller,
			value,
		}
	}

	fn set(p: &mut dyn Processor, id: &str, value: f32) {
		let i = p
			.info()
			.param_index(id)
			.unwrap_or_else(|| panic!("missing {id}"));
		p.set_param(i, value);
	}

	fn rack(values: &[(&str, f32)]) -> InstrumentRack {
		let mut p = InstrumentRack::new();
		p.prepare(SR, N);
		for &(id, v) in values {
			set(&mut p, id, v);
		}
		p
	}

	fn tone() -> Zone {
		let sample = SampleBuffer::mono(
			SR,
			(0..480)
				.map(|i| (crate::util::TAU * i as f32 / 96.0).sin() * 0.3)
				.collect(),
		)
		.shared();
		let mut z = Zone::new(sample, 0, 127, 60);
		z.loop_mode = LoopMode::Forward;
		z
	}

	fn block(p: &mut dyn Processor, events: &[MidiEvent]) -> [[f32; N]; 2] {
		let mut data = [[f32::NAN; N]; 2];
		let [l, r] = &mut data;
		p.process(l, r, events, &Transport::default());
		assert!(data.iter().flatten().all(|x| x.is_finite()));
		data
	}

	fn peak(signal: &[f32]) -> f32 {
		signal.iter().fold(0.0, |max, x| max.max(x.abs()))
	}

	#[test]
	fn reset_restores_the_mod_wheel_phase() {
		for id in ["ep_solo", "sample_solo"] {
			let mut p = rack(&[(id, 1.)]);
			p.set_zones(vec![tone()]);
			let events = [control(cc::MOD_WHEEL, 1.), on(60, 0.9)];
			block(&mut p, &events);
			let first = block(&mut p, &[]);
			p.reset();
			block(&mut p, &events);
			let replay = block(&mut p, &[]);
			assert!(first == replay, "{id} vibrato phase changed on replay");
		}
	}

	#[test]
	fn metadata_forwards_every_child_and_every_control_has_one_stable_target() {
		let mut codes = std::collections::BTreeSet::new();
		let mut names = std::collections::BTreeSet::new();
		assert_eq!(macro_targets().count(), INFO.params.len() - start(0));
		for (code, param) in macro_targets() {
			assert!(codes.insert(code));
			assert!(
				names.insert(param.name),
				"duplicate macro label {}",
				param.name
			);
			assert_eq!(code, macro_code(param.id) as usize);
			assert_eq!(INFO.param_index(param.id), target_index(code));
		}
		assert_eq!(macro_code("synth_level"), 1.);
		assert_eq!(macro_code("ep_brightness"), 161.);
		assert_eq!(macro_code("sample_gain"), 289.);
		assert_eq!(macro_code("sample_variation"), 311.);
		assert_eq!(macro_code("sample_vibrato"), 312.);
		assert_eq!(macro_code("drum_level"), 385.);
		for (i, child) in CHILDREN.iter().enumerate() {
			for param in child.params {
				let id = format!("{}{}", PREFIX[i], param.id);
				let p = INFO.param(&id).unwrap();
				assert_eq!(
					ParamInfo {
						id: param.id,
						name: param.name,
						..*p
					},
					*param
				);
			}
		}
		assert!(target_index(0).is_none());
		assert!(target_index(32).is_none());
		assert!(target_index(usize::MAX).is_none());
	}

	#[test]
	fn soloed_layers_match_their_standalone_voices_sample_for_sample() {
		for (i, (note, id, v)) in [
			(57, "fm_level", 62.0),
			(67, "bell", 72.0),
			(60, "transpose", 3.5),
			(38, "snare_wires", 3.0),
		]
		.into_iter()
		.enumerate()
		{
			let mut p = rack(&[("gain", 0.0)]);
			let mut child = crate::create(CHILDREN[i].id).unwrap();
			child.prepare(SR, N);
			for (key, value) in [
				("solo", 1.),
				("mute", 0.),
				("level", 0.),
				(id, v),
				("gain", -6.),
			] {
				set(&mut p, &format!("{}{key}", PREFIX[i]), value);
			}
			set(&mut *child, id, v);
			set(&mut *child, "gain", -6.);
			if i == SAMPLE {
				assert!(child.set_zones(vec![tone()]));
				assert!(p.set_zones(vec![tone()]));
			}
			child.reset();
			assert_eq!(p.latency(), 0);
			let events = [on(note, 0.82).with_offset(137), off(note).with_offset(431)];
			let expected = block(&mut *child, &events);
			assert!(peak(&expected[0]) > 0.001);
			assert_eq!(block(&mut p, &events), expected, "{}", PREFIX[i]);
		}
	}

	#[test]
	fn transposed_splits_follow_the_original_note_through_pedal_and_edits() {
		let mut p = rack(&[
			("sample_solo", 1.),
			("sample_shift", 12.),
			("sample_amp_release", 9.),
			("sample_key_low", 48.),
			("sample_key_high", 48.),
			("sample_vel_low", 0.5),
			("sample_vel_high", 0.75),
			("sample_bus_attack", 2.),
			("sample_bus_release", 9.),
		]);
		assert!(p.set_zones(vec![tone()]));
		let rejected = block(
			&mut p,
			&[on(47, 0.6), on(48, 0.49), on(48, 0.8), on(49, 0.7)],
		);
		assert_eq!(peak(&rejected[0]), 0.);
		assert!(peak(&block(&mut p, &[on(48, 0.5), control(cc::SUSTAIN, 1.)])[0]) > 0.01);
		let mut data = [0.; readings::MAX];
		let count = p.readings(&mut data);
		assert!(HeldNotes::decode(&data).is_held(48));
		let v = voice_readings::decode_voices(&data[..count])
			.next()
			.unwrap();
		assert_eq!((v.note, v.zone), (60, Some(0)));
		assert!(v.position.is_some());
		set(&mut p, "sample_shift", -12.);
		set(&mut p, "sample_key_low", 90.);
		block(&mut p, &[on(48, 0.)]);
		p.readings(&mut data);
		assert!(!HeldNotes::decode(&data).is_held(48));
		assert!(peak(&block(&mut p, &[])[0]) > 0.01);
		block(&mut p, &[control(cc::SUSTAIN, 0.)]);
		block(&mut p, &[]);
		assert_eq!(peak(&block(&mut p, &[])[0]), 0.);
	}

	#[test]
	fn retrigger_and_colliding_keys_cannot_leave_or_release_the_wrong_note() {
		let mut p = rack(&[("sample_solo", 1.), ("sample_amp_release", 4.)]);
		p.set_zones(vec![tone()]);
		block(&mut p, &[on(60, 0.9)]);
		set(&mut p, "sample_shift", 12.);
		block(&mut p, &[on(48, 0.9)]);
		assert!(peak(&block(&mut p, &[off(60)])[0]) > 0.01);
		assert!(peak(&block(&mut p, &[])[0]) > 0.01);
		set(&mut p, "sample_shift", 0.);
		block(&mut p, &[on(48, 0.9)]);
		assert_eq!(p.layers[SAMPLE].router.mapped[48], 48);
		set(&mut p, "sample_vel_high", 0.7);
		block(&mut p, &[on(48, 0.9)]);
		assert_eq!(peak(&block(&mut p, &[])[0]), 0.);
		assert!(p.layers[SAMPLE].router.mapped.iter().all(|&x| x == NONE));
	}

	#[test]
	fn same_frame_bursts_never_drop_note_off_or_panic_events() {
		let mut p = rack(&[("sample_solo", 1.), ("sample_amp_release", 4.)]);
		p.set_zones(vec![tone()]);
		let mut events = vec![on(60, 0.9); 2 * BATCH];
		events.push(off(60));
		block(&mut p, &events);
		assert_eq!(peak(&block(&mut p, &[])[0]), 0.);
		let mut ending = vec![control(cc::SUSTAIN, 1.).with_offset(999); 2 * BATCH];
		ending.push(on(60, 0.8).with_offset(999));
		assert_eq!(peak(&block(&mut p, &ending)[0]), 0.);
		assert!(peak(&block(&mut p, &[])[0]) > 0.01);
		block(&mut p, &[off(60), control(cc::ALL_SOUND_OFF, 0.)]);
		assert_eq!(peak(&block(&mut p, &[])[0]), 0.);
		assert!(p.layers.iter().all(|l| !l.gate.held.any() && !l.gate.pedal));
	}

	#[test]
	fn expression_before_note_and_detune_survive_remapping() {
		let mut p = rack(&[
			("sample_solo", 1.),
			("sample_shift", 12.),
			("sample_fine", 50.),
			("sample_filter_type", 1.),
			("sample_filter_cutoff", 370.),
		]);
		let mut reference = rack(&[
			("sample_solo", 1.),
			("sample_filter_type", 1.),
			("sample_filter_cutoff", 370.),
		]);
		for voice in [&mut p, &mut reference] {
			voice.set_zones(vec![tone()]);
		}
		let bend = |pitch, semitones| MidiEvent::NoteBend {
			offset: 0,
			pitch,
			semitones,
		};
		let timbre = |pitch| MidiEvent::NoteExpression {
			offset: 0,
			pitch,
			kind: NoteExpressionKind::Timbre,
			value: 0.72,
		};
		block(&mut p, &[bend(48, 1.5), timbre(48)]);
		block(&mut reference, &[]);
		assert_eq!(
			block(&mut p, &[on(48, 0.8)]),
			block(&mut reference, &[bend(60, 2.), timbre(60), on(60, 0.8)])
		);
		set(&mut p, "sample_shift", 0.);
		set(&mut p, "sample_fine", -50.);
		assert_eq!(block(&mut p, &[]), block(&mut reference, &[bend(60, 1.)]));
		assert_eq!(
			block(&mut p, &[bend(48, -1.)]),
			block(&mut reference, &[bend(60, -1.5)])
		);
	}

	#[test]
	fn ranged_macros_sum_before_clamping_and_reassignment_restores_the_manual_sound() {
		let mut p = rack(&[
			("synth_solo", 1.),
			("synth_pan", 0.25),
			("ep_bell", 68.),
			("macro1_target", macro_code("synth_pan")),
			("macro1_min", -25.),
			("macro1_max", 75.),
			("macro1_target2", macro_code("ep_bell")),
			("macro1_min2", 50.),
			("macro1_max2", -50.),
			("macro2_target", macro_code("synth_pan")),
			("macro2_max", -50.),
		]);
		let value = |p: &InstrumentRack, id: &str| p.applied[INFO.param_index(id).unwrap()];
		let audio = block(&mut p, &[on(60, 0.9)]);
		assert_eq!(value(&p, "synth_pan"), -0.25);
		assert_eq!(value(&p, "ep_bell"), 100.);
		assert!(peak(&audio[0]) > peak(&audio[1]));
		set(&mut p, "macro1", 100.);
		set(&mut p, "macro2", 100.);
		p.reset();
		assert_eq!(value(&p, "synth_pan"), 0.75);
		assert_eq!(value(&p, "ep_bell"), 18.);
		let changed = block(&mut p, &[on(60, 0.9)]);
		assert!(peak(&changed[0]) < peak(&changed[1]));
		set(&mut p, "macro1_target", 0.);
		set(&mut p, "macro1_target2", macro_code("drum_tune"));
		set(&mut p, "macro2", 0.);
		p.reset();
		assert_eq!(value(&p, "synth_pan"), 0.25);
		assert_eq!(value(&p, "ep_bell"), 68.);
		assert_eq!(value(&p, "drum_tune"), -12.);
	}

	#[test]
	fn layer_fx_and_gate_are_audible_and_do_not_leak_into_a_neighbor() {
		let play = |id, v, solo| {
			let mut p = rack(&[(solo, 1.), (id, v)]);
			let mut data = Vec::new();
			for i in 0..5 {
				let events = [on(64, 1.), off(64).with_offset(420)];
				data.extend(block(&mut p, if i == 0 { &events } else { &[] })[0]);
			}
			data
		};
		let dry = play("ep_bus_drive", 0., "ep_solo");
		let untouched = play("ep_bus_drive", 0., "synth_solo");
		for (id, value) in [
			("ep_bus_drive", 65.),
			("ep_bus_chorus", 45.),
			("ep_bus_lp", 200.),
			("ep_bus_hp", 1200.),
			("ep_bus_attack", 80.),
			("ep_bus_release", 5.),
		] {
			let wet = play(id, value, "ep_solo");
			assert!(
				dry.iter().zip(wet).any(|(a, b)| (a - b).abs() > 1e-3),
				"{id}"
			);
			assert_eq!(untouched, play(id, value, "synth_solo"));
		}
	}

	#[test]
	fn solo_and_mute_fade_without_losing_held_keys() {
		let mut p = rack(&[("sample_solo", 1.), ("sample_mute", 1.)]);
		p.set_zones(vec![tone()]);
		assert_eq!(peak(&block(&mut p, &[on(60, 1.)])[0]), 0.);
		set(&mut p, "sample_mute", 0.);
		let signal = block(&mut p, &[]);
		assert!(peak(&signal[0][..8]) < 0.002);
		assert!(peak(&signal[0][400..]) > 0.03);
		set(&mut p, "sample_mute", 1.);
		for _ in 0..8 {
			block(&mut p, &[]);
		}
		assert_eq!(peak(&block(&mut p, &[])[0]), 0.);
	}

	#[test]
	fn every_preset_mapping_resolves() {
		let presets = crate::factory_presets(INFO.id);
		for preset in presets {
			let mut seen = std::collections::HashSet::new();
			for &(id, v) in preset.params {
				assert!(seen.insert(id), "duplicate {} {id}", preset.name);
				let param = INFO
					.param(id)
					.unwrap_or_else(|| panic!("unknown {} {id}", preset.name));
				assert_eq!(param.clamp(v), Some(v), "{id}");
				if id.contains("_target") {
					assert!(target_index(v as usize).is_some());
				}
			}
		}
	}

	fn patch(name: &str) -> InstrumentRack {
		let preset = crate::factory_presets(INFO.id)
			.iter()
			.find(|p| p.name == name)
			.unwrap();
		rack(preset.params)
	}

	#[test]
	fn bass_macro_inverts_the_phase_locked_sub() {
		let mut p = patch("Layer Bass");
		let original = block(&mut p, &[on(40, 0.9)]);
		p.reset();
		assert_eq!(original, block(&mut p, &[on(40, 0.9)]));
		set(&mut p, "macro1", 100.);
		p.reset();
		let rotated = block(&mut p, &[on(40, 0.9)]);
		assert!(
			original[0]
				.iter()
				.zip(rotated[0])
				.any(|(a, b)| (a - b).abs() > 0.05)
		);
	}

	#[test]
	fn warm_keys_keeps_the_tines_below_the_piano() {
		let mut p = patch("Warm Keys");
		let mut levels = [0.0f32; 4];
		for i in 0..10 {
			let notes = [on(48, 0.74), on(55, 0.79), on(63, 0.77), on(67, 0.8)];
			block(&mut p, if i == 0 { &notes } else { &[] });
			let mut data = [0.; readings::MAX];
			p.readings(&mut data);
			for (level, sample) in levels.iter_mut().zip(data) {
				*level = level.max(sample);
			}
		}
		let [piano, tines, sample, drum] = levels;
		assert!(tines > 0.005 && tines < 0.5 * piano, "{levels:?}");
		assert_eq!((sample, drum), (0., 0.));
	}

	#[test]
	fn attack_and_body_macros_isolate_sample_and_modeled_hit() {
		let mut p = patch("Attack and Body");
		let mut z = tone();
		z.root_key = 36;
		z.loop_mode = LoopMode::Off;
		p.set_zones(vec![z]);
		let mut levels = |attack, body| {
			set(&mut p, "macro1", attack);
			set(&mut p, "macro2", body);
			p.reset();
			block(&mut p, &[on(36, 1.)]);
			let mut data = [0.; readings::MAX];
			p.readings(&mut data);
			assert_eq!((data[0], data[1]), (0., 0.));
			(data[SAMPLE], data[DRUM])
		};
		let (attack, body) = levels(50., 50.);
		let (more_attack, same_body) = levels(100., 50.);
		let (same_attack, more_body) = levels(50., 100.);
		assert!(attack > 0.001 && more_attack > 2. * attack);
		assert!(body > 0.001 && more_body > 1.5 * body);
		assert_eq!((attack, body), (same_attack, same_body));
	}
}
