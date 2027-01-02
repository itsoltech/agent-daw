//! Drum Designer models the struck head, the shell and the contact separately.
//! Hits are one-shots. The MIDI offset is never randomized. Each key advances
//! its own sequence of strike variations, independent of tempo or block size.
//! Articulations on one surface share hand alternation and rebound.
//!
//! The first eight readings are trigger counters in [`GROUPS`] order. Then
//! [`NOTE_TRIGGERS_START`] + (key - 35) counts each GM key 35 through 81.
//! Compare successive readings for changes. They wrap at 2^24 and reset to zero.

mod touch;

use self::touch::{Performance, Touch};
use super::percussion::{PercParams, Percussion};
use crate::processor::{
	DeviceInfo, DeviceRole, MidiEvent, ParamInfo, Processor, Transport, cc, readings,
};
use crate::util::biquad::{Biquad, BiquadCoeffs};
use crate::util::delay_line::DelayLine;
use crate::util::envelope::{DecayEnv, decay_coeff};
use crate::util::smoother::Smoother;
use crate::util::{ParamValues, Rng, TAU, db_to_gain, event_spans, flush};

pub const GROUPS: [&str; 8] = ["kick", "snare", "clap", "hat", "tom", "cym", "perc", "rim"];
pub const NOTE_TRIGGERS_START: usize = GROUPS.len();
const RIM: usize = readings::DRUM_VOICES;
const N_READINGS: usize = NOTE_TRIGGERS_START + 47;
const _: () = assert!(N_READINGS <= readings::MAX);

/// Voice group for a General MIDI percussion key. The first seven groups
/// share the Drum Machine counter layout. The cross stick has its own group.
pub fn group(note: u8) -> Option<usize> {
	Some(match note {
		35 | 36 => readings::DRUM_KICK,
		37 => RIM,
		38 | 40 => readings::DRUM_SNARE,
		39 => readings::DRUM_CLAP,
		42 | 44 | 46 => readings::DRUM_HATS,
		41 | 43 | 45 | 47 | 48 | 50 => readings::DRUM_TOMS,
		49 | 51..=53 | 55 | 57 | 59 => readings::DRUM_CYMBALS,
		54 | 56 | 58 | 60..=81 => readings::DRUM_PERC,
		_ => return None,
	})
}

pub fn plays(note: u8) -> bool {
	group(note).is_some()
}

const fn tune(id: &'static str, name: &'static str) -> ParamInfo {
	ParamInfo::new(
		id,
		name,
		-12.0,
		12.0,
		0.0,
		"semitones",
		"Pitch offset for new strikes. Use fractional values for fine tuning.",
	)
}

const fn shell(id: &'static str, name: &'static str) -> ParamInfo {
	ParamInfo::new(
		id,
		name,
		-12.0,
		12.0,
		0.0,
		"semitones",
		"Shift the shell resonances relative to the head. Turn up Body to hear them clearly.",
	)
}

const fn level(id: &'static str, name: &'static str, default: f32) -> ParamInfo {
	ParamInfo::new(
		id,
		name,
		-60.0,
		6.0,
		default,
		"dB",
		"Level of new strikes in this group. At -60 dB new strikes are silent.",
	)
}

const fn percent(
	id: &'static str,
	name: &'static str,
	default: f32,
	description: &'static str,
) -> ParamInfo {
	ParamInfo::new(id, name, 0.0, 100.0, default, "%", description)
}

const fn ms(
	id: &'static str,
	name: &'static str,
	min: f32,
	max: f32,
	default: f32,
	description: &'static str,
) -> ParamInfo {
	ParamInfo::new(id, name, min, max, default, "ms", description)
}

const BODY: &str = "Amount of the resonant shell alongside the main tone.";
const DAMP: &str = "Shorten the drum ring. Higher modes die first, like a cloth on the head.";
const STICK: &str = "Level of the short, filtered stick impulse at contact.";

// Keep each index next to its metadata. The order also determines the control
// layout when a host groups controls by their ID prefix.
macro_rules! params {
	($($key:ident: $info:expr),+ $(,)?) => {
		#[derive(Clone, Copy)]
		enum Param { $($key,)+ Count }
		const N_PARAMS: usize = Param::Count as usize;
		static PARAMS: [ParamInfo; N_PARAMS] = [$($info,)+];
	};
}

params! {
	KickTune: tune("kick_tune", "Kick Tune"),
	KickDecay: ms("kick_decay", "Kick Decay", 60.0, 2_500.0, 510.0, "Length of the kick membrane. Try 350 ms for tight kicks or 1500 ms for a sustained sub."),
	KickSweep: percent("kick_sweep", "Kick Sweep", 48.0, "Initial pitch drop from the impact. At zero the head keeps a steady pitch."),
	KickBeater: percent("kick_beater", "Kick Beater", 52.0, "Beater contact and hard knock at the front of the kick."),
	KickBody: percent("kick_body", "Kick Body", 56.0, BODY),
	KickShell: shell("kick_shell", "Kick Shell Tune"),
	KickDamping: percent("kick_damping", "Kick Damping", 34.0, DAMP),
	KickLevel: level("kick_level", "Kick Level", 0.0),

	SnareTune: tune("snare_tune", "Snare Tune"),
	SnareDecay: ms("snare_decay", "Snare Decay", 40.0, 1_200.0, 285.0, "Length of the snare head. Wire Decay sets the buzz independently."),
	SnareBody: percent("snare_body", "Snare Body", 58.0, BODY),
	SnareShell: shell("snare_shell", "Snare Shell Tune"),
	SnareStick: percent("snare_stick", "Snare Stick", 62.0, STICK),
	SnareWires: percent("snare_wires", "Snare Wires", 66.0, "Amount of wire rattle excited by the moving snare head. Zero leaves head and stick."),
	SnareWireDecay: ms("snare_wire_decay", "Snare Wire Decay", 35.0, 1_200.0, 285.0, "Length of the wire buzz after a hard strike. Ghost strokes settle sooner."),
	SnareBrightness: percent("snare_brightness", "Snare Brightness", 42.0, "Shift the filtered wire noise from a dark rasp to a bright sizzle."),
	SnareDamping: percent("snare_damping", "Snare Damping", 38.0, DAMP),
	SnareLevel: level("snare_level", "Snare Level", -1.0),

	ClapTune: tune("clap_tune", "Clap Tune"),
	ClapDecay: ms("clap_decay", "Clap Decay", 45.0, 950.0, 245.0, "Decay of the last clap in the hand cluster."),
	ClapSpread: ms("clap_spread", "Clap Spread", 1.0, 22.0, 10.0, "Spacing of the individual hand contacts inside one clap."),
	ClapLevel: level("clap_level", "Clap Level", -1.0),

	HatTune: tune("hat_tune", "Hat Tune"),
	HatDecay: ms("hat_decay", "Closed Hat Decay", 15.0, 450.0, 96.0, "Closed hi-hat length. The pedal stroke is shorter."),
	HatOpenDecay: ms("hat_open_decay", "Open Hat Decay", 50.0, 2_200.0, 625.0, "Open hi-hat ring. A closed or pedal stroke damps the ringing plates."),
	HatMetal: percent("hat_metal", "Hat Metal", 42.0, "Amount of inharmonic plate resonances in the hats."),
	HatBrightness: percent("hat_brightness", "Hat Brightness", 44.0, "Move the filtered wash and stick contact up or down in frequency."),
	HatLevel: level("hat_level", "Hat Level", -8.0),

	TomTune: tune("tom_tune", "Tom Tune"),
	TomDecay: ms("tom_decay", "Tom Decay", 60.0, 2_000.0, 540.0, "Length of the six tom heads, from low floor to high rack."),
	TomStick: percent("tom_stick", "Tom Stick", 45.0, STICK),
	TomBody: percent("tom_body", "Tom Body", 54.0, BODY),
	TomShell: shell("tom_shell", "Tom Shell Tune"),
	TomDamping: percent("tom_damping", "Tom Damping", 26.0, DAMP),
	TomLevel: level("tom_level", "Tom Level", -4.5),

	CymTune: tune("cym_tune", "Cymbal Tune"),
	CymDecay: ms("cym_decay", "Cymbal Decay", 200.0, 5_000.0, 1_820.0, "Length of the main crash. Rides, china, bell and splash have their own shorter envelopes."),
	CymBell: percent("cym_bell", "Cymbal Bell", 45.0, "Strength of the pitched ping over the cymbal wash, most apparent on the ride bell."),
	CymBrightness: percent("cym_brightness", "Cymbal Brightness", 44.0, "Move the noise bands from dark and smoky to bright and cutting."),
	CymLevel: level("cym_level", "Cymbal Level", -13.5),

	PercTune: tune("perc_tune", "Percussion Tune"),
	PercDecay: ParamInfo::new("perc_decay", "Percussion Decay", 25.0, 250.0, 100.0, "%", "Scale the natural decay times of the hand percussion."),
	PercLevel: level("perc_level", "Percussion Level", -5.0),

	RimTune: tune("rim_tune", "Rim Tune"),
	RimDecay: ms("rim_decay", "Rim Decay", 20.0, 500.0, 102.0, "Length of the high cross-stick knock."),
	RimStick: percent("rim_stick", "Rim Stick", 74.0, STICK),
	RimBody: percent("rim_body", "Rim Body", 65.0, BODY),
	RimShell: shell("rim_shell", "Rim Shell Tune"),
	RimLevel: level("rim_level", "Rim Level", -1.5),

	Tune: tune("tune", "Kit Tune"),
	Tone: percent("tone", "Tone", 40.0, "High shelf on the kit and its room. 50% is flat."),
	Room: percent("room", "Room", 17.0, "Level of the short, damped stereo reflections around the kit."),
	Variation: percent("variation", "Variation", 28.0, "Vary contact, tuning, decay, noise and strength on successive hits of each key. Set this, Hands, Position and Rebound to zero for identical repeats."),
	Seed: ParamInfo::new("seed", "Seed", 0.0, 65_535.0, 71.0, "", "Integer seed of the per-key strike sequences. Change this to audition another take at the same timing."),
	Gain: ParamInfo::new("gain", "Gain", -60.0, 12.0, 0.0, "dB", "Whole kit level before the peak softener."),
	Hands: percent("hands", "Hands", 0.0, "Alternate firm and light stick contacts on each drum or cymbal. Snare strokes share a pair of hands, as do closed and open hats. Pedal strokes leave the sticks alone."),
	Position: percent("position", "Position", 0.0, "Move strikes towards the rim. Trade low snare tone for overtones and a bright hat tip for a broader wash. Seed varies the contact points."),
	Rebound: percent("rebound", "Rebound", 0.0, "Soften the next strike while the head or plates are still moving. Strong hits leave more motion. Try a ghost note close behind a snare accent."),
}

pub static INFO: DeviceInfo = DeviceInfo {
	id: "drum_designer",
	name: "Drum Designer",
	role: DeviceRole::Instrument,
	description: "Modelled one-shot kit on GM keys 35-81. Play kick 36 (lower 35), cross stick 37, \
		snare 38 (velocity 0.15-0.35 for ghost notes), clap 39 and snare rimshot 40. Closed 42 \
		and pedal 44 choke open hat 46. Toms rise from 41 through 43, 45, 47, 48 to 50. Crash \
		49/57, ride 51/59, china 52, bell 53, splash 55. Tambourine 54, cowbell 56, vibraslap 58, \
		bongos 60/61, muted/open/low conga 62/63/64, timbales 65/66, agogo 67/68, cabasa 69, \
		maracas 70, whistles 71/72, guiro 73/74, claves 75, woodblocks 76/77, cuica 78/79, \
		muted/open triangle 80/81. Tune the head and shell separately. Velocity changes the attack, \
		ring and colour. Use Hands for sticking, Position for contact point and Rebound for close \
		repeats. Variation and Seed vary the strikes without moving the notes. Tone, room \
		and gain follow automation during the tail. Other controls shape the next hit.",
	params: &PARAMS,
};

type Parameters = ParamValues<N_PARAMS>;

fn ratio(semitones: f32) -> f32 {
	(semitones / 12.0).exp2()
}

// Mix the note number, strike count and patch seed before seeding xorshift.
// Adjacent keys and strokes should not start with the same few noise samples.
fn scramble(mut x: u32) -> u32 {
	x ^= x >> 16;
	x = x.wrapping_mul(0x7feb_352d);
	x ^= x >> 15;
	x = x.wrapping_mul(0x846c_a68b);
	x ^ (x >> 16)
}

#[derive(Clone, Copy)]
struct Noise {
	fixed: Rng,
	take: Rng,
	fixed_gain: f32,
	take_gain: f32,
}

impl Noise {
	#[inline]
	fn tick(&mut self) -> f32 {
		self.fixed.bipolar() * self.fixed_gain + self.take.bipolar() * self.take_gain
	}
}

struct Strike {
	note: u8,
	rate: f32,
	gain: f32,
	hardness: f32,
	time: f32,
	tune: f32,
	scatter: f32,
	noise: Noise,
}

impl Strike {
	fn new(note: u8, velocity: f32, rate: f32, count: u32, p: &Parameters) -> Self {
		let variation = p.get(Param::Variation as usize) * 0.01;
		let seed = p.choice(Param::Seed as usize) as u32;
		let key = scramble(u32::from(note));
		let mut rng = Rng::new(scramble(
			key ^ (seed << 16) ^ count.wrapping_mul(0x9e37_79b9),
		));
		let mut jitter = || rng.bipolar() * variation;
		let hardness = (velocity + 0.14 * jitter()).clamp(0.0, 1.0);
		let time = (0.58 + 0.42 * velocity) * (1.0 + 0.18 * jitter());
		let gain = 1.2 * velocity * (0.72 + 0.28 * velocity) * (1.0 + 0.10 * jitter());
		let tune = p.get(Param::Tune as usize) + jitter() * if note <= 36 { 0.20 } else { 0.48 };
		let scatter = 1.0 + 0.22 * jitter();
		// Blend the fixed and per-strike noise at constant power. At zero
		// variation even the noise waveform repeats, regardless of the seed.
		let noise = Noise {
			fixed: Rng::new(key),
			take: rng,
			fixed_gain: (1.0 - variation * variation).sqrt(),
			take_gain: variation,
		};
		Self {
			note,
			rate,
			gain,
			hardness,
			time,
			tune,
			scatter,
			noise,
		}
	}
}

/// One free, exponentially damped mode of the resonant body. Rotating the
/// complex amplitude needs no trig in the sample loop. Drop inaudible modes
/// near Nyquist instead of folding them back into the kit.
#[derive(Clone, Copy, Default)]
struct Mode {
	x: f32,
	y: f32,
	c: f32,
	s: f32,
}

impl Mode {
	fn new(hz: f32, gain: f32, ms: f32, rate: f32) -> Self {
		let fade = ((0.48 - hz / rate) * 10.0).clamp(0.0, 1.0);
		let (s, c) = (TAU * hz / rate).sin_cos();
		let decay = decay_coeff(ms, rate);
		Self {
			x: gain * fade,
			y: 0.0,
			c: decay * c,
			s: decay * s,
		}
	}

	#[inline]
	fn tick(&mut self) -> f32 {
		let x = self.c * self.x - self.s * self.y;
		self.y = flush(self.s * self.x + self.c * self.y);
		self.x = flush(x);
		self.y
	}
}

#[derive(Clone, Copy, Default)]
struct Head {
	phase: f32,
	step: f32,
	amp: DecayEnv,
	sweep: DecayEnv,
}

impl Head {
	fn new(hz: f32, gain: f32, ms: f32, bend: f32, bend_ms: f32, rate: f32) -> Self {
		let mut head = Self {
			step: hz / rate,
			..Self::default()
		};
		head.amp.trigger(gain, ms, rate);
		head.sweep.trigger(bend, bend_ms, rate);
		head
	}

	#[inline]
	fn tick(&mut self) -> f32 {
		if !self.amp.is_active() {
			return 0.0;
		}
		self.phase += (self.step * (1.0 + self.sweep.tick())).min(0.45);
		if self.phase >= 1.0 {
			self.phase -= 1.0;
		}
		(TAU * self.phase).sin() * self.amp.tick()
	}
}

/// Band-limited contact noise, or the longer wire / plate wash. The impulse
/// is injected into the contact band only, once at each physical impact.
#[derive(Clone, Copy, Default)]
struct Band {
	filter: Biquad,
	coeffs: BiquadCoeffs,
	env: DecayEnv,
	gain: f32,
	impulse: f32,
}

impl Band {
	fn new(hz: f32, q: f32, gain: f32, ms: f32, rate: f32) -> Self {
		let mut band = Self {
			coeffs: BiquadCoeffs::bandpass(hz.min(rate * 0.415), q, rate),
			gain: gain * (rate / 48_000.0).sqrt(),
			..Self::default()
		};
		band.env.trigger(1.0, ms, rate);
		band
	}

	#[inline]
	fn tick(&mut self, noise: f32) -> f32 {
		if !self.env.is_active() {
			return 0.0;
		}
		let x = self.filter.process(&self.coeffs, noise + self.impulse);
		self.impulse = 0.0;
		x * self.gain * self.env.tick()
	}
}

#[derive(Clone, Copy, Default)]
struct Contacts {
	remaining: u32,
	interval: u32,
	next: u32,
	envelope: DecayEnv,
	falloff: f32,
}

#[derive(Clone, Copy)]
struct Voice {
	note: u8,
	left: u32,
	age: u32,
	attack: f32,
	pan: [f32; 2],
	head: Head,
	body: [Mode; 4],
	noise: Noise,
	stick: Band,
	wash: Band,
	contacts: Contacts,
}

impl Voice {
	fn silent() -> Self {
		Self {
			note: 0,
			left: 0,
			age: 0,
			attack: 1.0,
			pan: [0.0; 2],
			head: Head::default(),
			body: [Mode::default(); 4],
			noise: Noise {
				fixed: Rng::new(1),
				take: Rng::new(1),
				fixed_gain: 0.0,
				take_gain: 0.0,
			},
			stick: Band::default(),
			wash: Band::default(),
			contacts: Contacts::default(),
		}
	}

	fn strike(h: Strike, group: usize, p: &Parameters, touch: Touch) -> Self {
		use Param::*;
		let get = |id: Param| p.get(id as usize);
		let amount = |id| get(id) * 0.01;
		let pitch = |id| ratio(get(id) + h.tune);
		let rate = h.rate;
		// Different grips change the contact spectrum and impulse. Leave the
		// original attack ramp and the start sample of every voice intact.
		let Touch {
			hand,
			edge,
			rebound,
		} = touch;
		let hard = (h.hardness + 0.12 * hand - 0.18 * rebound).clamp(0.0, 1.0);
		let contact = (0.24 + 0.76 * hard) * (1.0 + 0.12 * hand - 0.17 * rebound);
		let time = h.time * (1.0 - 0.24 * rebound);
		let mut v = Self {
			note: h.note,
			noise: h.noise,
			..Self::silent()
		};
		let mut onset = 0.09 + 2.1 * (1.0 - h.hardness).powi(2);
		let (level, pan, length) = match group {
			readings::DRUM_KICK => {
				let tune = pitch(KickTune);
				let hz = if h.note == 35 { 45.0 } else { 52.0 } * tune;
				let damp = amount(KickDamping);
				let ms = get(KickDecay) * time * (1.0 - 0.48 * damp);
				let bend = amount(KickSweep) * (1.5 + 2.8 * hard);
				let [fundamental, low, mid, high] = touch.membrane();
				v.head = Head::new(hz, 0.62 * fundamental, ms, bend, 62.0, rate);
				let shell = hz * ratio(get(KickShell));
				let body = amount(KickBody) * h.scatter;
				let ring = ms * (0.70 - 0.57 * damp);
				let beater = amount(KickBeater) * contact;
				v.body = [
					Mode::new(shell * 1.61, 0.24 * body * low, ring, rate),
					Mode::new(shell * 2.17, 0.14 * body * mid, ring * 0.72, rate),
					Mode::new(
						shell * 3.63,
						0.11 * body * contact * high,
						ring * 0.42,
						rate,
					),
					Mode::new(710.0 * tune, 0.145 * beater, 23.0, rate),
				];
				v.stick = Band::new(
					(920.0 + 2_280.0 * hard) * tune,
					0.8,
					0.64 * beater,
					24.0,
					rate,
				);
				(KickLevel, 0.0, ms.max(24.0))
			}
			readings::DRUM_SNARE => {
				let rimshot = h.note == 40;
				let tune = pitch(SnareTune);
				let hz = if rimshot { 203.0 } else { 181.0 } * tune;
				let damp = amount(SnareDamping);
				let ms = get(SnareDecay) * time * (1.0 - 0.52 * damp);
				// Soft strokes barely load the head. The shorter wire response
				// becomes more prominent relative to its pitch on ghost notes.
				let [fundamental, low, mid, high] = touch.membrane();
				let head = (0.12 + 0.20 * hard) * fundamental;
				v.head = Head::new(hz, head, ms, 0.32 * contact, 53.0, rate);
				let shell = hz * ratio(get(SnareShell));
				let body = amount(SnareBody) * h.scatter;
				let ring = ms * (1.0 - 0.78 * damp);
				let stick = amount(SnareStick) * contact;
				v.body = [
					Mode::new(shell * 1.59, 0.21 * body * low, ring, rate),
					Mode::new(shell * 2.14, 0.17 * body * contact * mid, ring * 0.81, rate),
					Mode::new(shell * 2.87, 0.14 * body * contact * high, ring * 0.6, rate),
					Mode::new(
						1_605.0 * tune,
						if rimshot { 0.35 } else { 0.11 } * stick,
						if rimshot { 90.0 } else { 28.0 },
						rate,
					),
				];
				v.stick = Band::new(
					(1_200.0 + 1_850.0 * hard) * tune * (1.0 + 0.25 * edge),
					1.1,
					0.69 * stick,
					31.0,
					rate,
				);
				// Wires already in motion rattle under a lighter return stroke
				// even as the head's own sustain shortens.
				let wires = amount(SnareWires) * (1.0 + 0.18 * rebound);
				let hz = (1_650.0 + 6_200.0 * amount(SnareBrightness)) * (0.57 + 0.51 * hard);
				let buzz = get(SnareWireDecay) * h.time * (1.0 - 0.18 * damp);
				v.wash = Band::new(hz * tune.sqrt(), 0.52, 1.18 * wires, buzz, rate);
				(SnareLevel, -0.035, ms.max(buzz).max(90.0))
			}
			RIM => {
				let hz = 1_612.0 * pitch(RimTune);
				let ms = get(RimDecay) * time;
				let shell = hz * ratio(get(RimShell));
				let body = amount(RimBody) * h.scatter;
				let stick = amount(RimStick) * contact * (1.0 + 0.17 * edge);
				v.body = [
					Mode::new(hz, 0.38 * stick, ms * 0.72, rate),
					Mode::new(hz * 1.89, 0.16 * stick, ms * 0.41, rate),
					Mode::new(shell * 0.265, 0.40 * body, ms, rate),
					Mode::new(shell * 0.57, 0.24 * body, ms * 0.80, rate),
				];
				v.stick = Band::new(hz * (1.2 + hard), 1.35, 0.86 * stick, 16.0, rate);
				(RimLevel, -0.06, ms.max(16.0))
			}
			readings::DRUM_TOMS => {
				let (base, pan) = match h.note {
					41 => (82.4, 0.38),
					43 => (98.0, 0.26),
					45 => (110.0, 0.12),
					47 => (130.8, -0.08),
					48 => (146.8, -0.19),
					_ => (174.6, -0.29),
				};
				let tune = pitch(TomTune);
				let hz = base * tune;
				let damp = amount(TomDamping);
				let ms = get(TomDecay) * time * (1.0 - 0.54 * damp);
				let [fundamental, low, mid, high] = touch.membrane();
				v.head = Head::new(hz, 0.56 * fundamental, ms, 0.47 * contact, 103.0, rate);
				let shell = hz * ratio(get(TomShell));
				let body = amount(TomBody) * h.scatter;
				let ring = ms * (0.97 - 0.76 * damp);
				v.body[0] = Mode::new(shell * 1.595, 0.23 * body * low, ring, rate);
				v.body[1] = Mode::new(shell * 2.135, 0.16 * body * mid, ring * 0.66, rate);
				v.body[2] = Mode::new(
					shell * 2.91,
					0.10 * body * contact * high,
					ring * 0.44,
					rate,
				);
				v.stick = Band::new(
					(1_100.0 + hard * 1_350.0) * tune,
					0.85,
					0.75 * amount(TomStick) * contact,
					31.0,
					rate,
				);
				(TomLevel, pan, ms.max(31.0))
			}
			readings::DRUM_HATS => {
				let tune = pitch(HatTune);
				let open = h.note == 46;
				let pedal = h.note == 44;
				let ms = time
					* if open {
						get(HatOpenDecay)
					} else if pedal {
						get(HatDecay) * 0.62
					} else {
						get(HatDecay)
					};
				// At the edge the shoulder of the stick excites a wider patch
				// of plate. The narrow ping gives way to a broader wash.
				let metal = amount(HatMetal) * h.scatter * (1.0 - 0.35 * edge);
				let colour = (0.62 + 0.84 * amount(HatBrightness)) * (0.68 + 0.36 * hard);
				let hz = if pedal { 2_730.0 } else { 3_120.0 } * tune;
				let level = if open {
					0.54
				} else if pedal {
					0.78
				} else {
					1.0
				};
				let ring = ms * if open { 0.69 } else { 0.93 };
				for (mode, (r, g)) in
					v.body
						.iter_mut()
						.zip([(1.0, 0.11), (1.42, 0.18), (2.18, 0.16), (2.87, 0.11)])
				{
					*mode = Mode::new(hz * r, g * metal * level, ring / r.sqrt(), rate);
				}
				let centre = colour * tune * (1.0 + 0.10 * hand - 0.22 * edge);
				v.stick = Band::new(
					9_200.0 * centre,
					1.45 - 0.42 * edge,
					0.72 * contact * level * (1.0 - 0.32 * edge),
					ms.min(48.0),
					rate,
				);
				v.wash = Band::new(
					7_500.0 * centre,
					0.95 - 0.25 * edge,
					0.82 * level * (1.0 + 0.14 * edge),
					ms,
					rate,
				);
				(HatLevel, -0.23, ms)
			}
			readings::DRUM_CYMBALS => {
				// Crash, china and splash have a slow bloom and a short ping.
				// Ride strokes excite the bell more and sustain a narrower wash.
				let (base, length, ping, wash, pan) = match h.note {
					49 => (1_120.0, 1.0, 0.28, 1.0, -0.42),
					51 => (865.0, 0.79, 0.83, 0.62, 0.36),
					52 => (728.0, 0.65, 0.39, 1.1, 0.45),
					53 => (1_206.0, 0.66, 1.45, 0.34, 0.34),
					55 => (1_730.0, 0.39, 0.34, 0.93, -0.21),
					57 => (972.0, 0.94, 0.31, 1.0, 0.23),
					_ => (748.0, 0.86, 0.74, 0.68, 0.42),
				};
				let tune = pitch(CymTune);
				let hz = base * tune;
				let bell = ping * amount(CymBell) * h.scatter * (1.0 - 0.4 * edge);
				let ms = get(CymDecay) * time * length;
				let ring = ms * (0.19 + 0.43 * ping);
				for (mode, (r, g)) in
					v.body
						.iter_mut()
						.zip([(1.0, 0.36), (1.51, 0.24), (2.56, 0.21), (4.39, 0.14)])
				{
					*mode = Mode::new(hz * r, g * bell, ring / r.sqrt(), rate);
				}
				let colour = (0.61 + 0.9 * amount(CymBrightness)) * (0.68 + 0.38 * hard) * tune;
				let centre = if h.note == 52 { 3_860.0 } else { 6_420.0 };
				v.stick = Band::new(9_300.0 * colour, 1.1, 0.78 * contact, 76.0, rate);
				v.wash = Band::new(centre * colour, 0.82 - 0.18 * edge, 0.92 * wash, ms, rate);
				(CymLevel, pan, ms)
			}
			readings::DRUM_CLAP => {
				let tune = pitch(ClapTune);
				let ms = get(ClapDecay) * h.time;
				let spread = get(ClapSpread) * h.scatter;
				let hz = (1_060.0 + 420.0 * hard) * tune;
				v.stick = Band::new(hz, 1.15, 1.45 * contact, 2.4 * spread, rate);
				v.wash = Band::new(2_425.0 * tune, 0.84, 0.65, ms, rate);
				v.repeat(3, spread, 0.93, rate);
				(ClapLevel, 0.04, ms.max(spread * 5.4))
			}
			_ => {
				// GM 58 vibraslap. A struck box rattles as its teeth rebound.
				let tune = pitch(PercTune);
				let ms = 550.0 * amount(PercDecay) * h.time;
				let spread = 14.0 / tune.sqrt();
				v.body[0] = Mode::new(480.0 * tune, 0.4 * contact, 85.0, rate);
				v.stick = Band::new(2_620.0 * tune, 2.8, 1.2 * contact, 21.0, rate);
				v.wash = Band::new(3_420.0 * tune, 1.8, 0.42, ms, rate);
				v.repeat(
					(ms / spread) as u32,
					spread,
					decay_coeff(ms, 1_000.0 / spread),
					rate,
				);
				(PercLevel, 0.31, ms.max(85.0))
			}
		};
		let db = get(level);
		let amp = if db <= -60.0 {
			0.0
		} else {
			h.gain * db_to_gain(db)
		};
		v.pan = [
			amp * (1.0_f32 - pan).min(1.0),
			amp * (1.0_f32 + pan).min(1.0),
		];
		if matches!(h.note, 49 | 52 | 55 | 57) {
			onset += 1.2;
		}
		v.attack = (0.001 * rate * onset).max(1.0).recip();
		v.stick.impulse = 1.6 * contact;
		// 100 dB of decay, then retire even the slowest mode.
		v.left = (length * rate / 600.0).ceil() as u32;
		v
	}

	fn repeat(&mut self, remaining: u32, ms: f32, falloff: f32, rate: f32) {
		let interval = (ms * 0.001 * rate).round().max(1.0) as u32;
		self.contacts = Contacts {
			remaining,
			interval,
			next: interval,
			envelope: self.stick.env,
			falloff,
		};
	}

	#[inline]
	fn tick(&mut self, fade: f32) -> (f32, f32) {
		let taps = &mut self.contacts;
		if taps.remaining > 0 && self.age == taps.next {
			taps.remaining -= 1;
			taps.next += taps.interval;
			self.stick.gain *= taps.falloff;
			self.stick.env = taps.envelope;
			self.stick.impulse = 0.6;
		}
		let head = self.head.tick();
		let mut x = head;
		for mode in &mut self.body {
			x += mode.tick();
		}
		if self.stick.env.is_active() || self.wash.env.is_active() {
			let noise = self.noise.tick();
			let wash = self.wash.tick(noise);
			x += self.stick.tick(noise)
				+ match self.note {
					// The underside of the snare excites the wires on each excursion.
					38 | 40 => wash * (0.80 + 1.5 * head.abs()),
					49 | 52 | 55 | 57 => wash * (self.age as f32 * self.attack * 0.075).min(1.0),
					_ => wash,
				};
		}
		self.age += 1;
		let amp = (self.age as f32 * self.attack).min(1.0) * (self.left as f32 * fade).min(1.0);
		self.left -= 1;
		(x * amp * self.pan[0], x * amp * self.pan[1])
	}
}

/// A mono send to staggered wall reflections. High-pass the send to keep the
/// kick centred and damp the recirculated highs on each pass through the room.
#[derive(Default)]
struct Room {
	line: DelayLine,
	taps: [usize; 6],
	low: f32,
	damped: f32,
	hp: f32,
	lp: f32,
}

impl Room {
	fn prepare(&mut self, rate: f32) {
		self.taps =
			[5.1, 7.7, 11.3, 14.9, 21.1, 28.7].map(|ms| (ms * 0.001 * rate).round() as usize);
		self.line.allocate(self.taps[5]);
		self.hp = 1.0 - (-TAU * 135.0 / rate).exp();
		self.lp = 1.0 - (-TAU * 5_200.0 / rate).exp();
	}

	fn reset(&mut self) {
		self.line.clear();
		self.low = 0.0;
		self.damped = 0.0;
	}

	#[inline]
	fn tick(&mut self, input: f32) -> (f32, f32) {
		let tap = |i: usize| self.line.read_int(self.taps[i]);
		let l = 0.54 * tap(0) - 0.37 * tap(3) + 0.28 * tap(4);
		let r = 0.51 * tap(1) + 0.33 * tap(2) - 0.29 * tap(5);
		self.low = flush(self.low + self.hp * (input - self.low));
		let send = input - self.low + 0.24 * (l + r);
		self.damped = flush(self.damped + self.lp * (send - self.damped));
		self.line.push(self.damped);
		(l, r)
	}
}

const VOICES: usize = 16;

pub struct DrumDesigner {
	params: Parameters,
	rate: f32,
	voices: [Voice; VOICES],
	count: usize,
	fade_samples: u32,
	perc: Percussion,
	perc_rng: Rng,
	perc_left: u32,
	triggers: [u32; N_READINGS],
	performance: Performance,
	room: Room,
	room_level: Smoother,
	tone: Smoother,
	low: [f32; 2],
	crossover: f32,
	gain: Smoother,
}

fn tone_gain(tone: f32) -> f32 {
	db_to_gain((tone - 50.0) * 0.18)
}

/// Unity up to the knee. Leave headroom for coincident accents, even with
/// overlapping hits and the individual level controls turned all the way up.
#[inline]
fn soften(x: f32) -> f32 {
	let over = x.abs() - 0.54;
	if over <= 0.0 {
		x
	} else {
		(0.54 + 0.24 * over / (0.24 + over)).copysign(x)
	}
}

impl Default for DrumDesigner {
	fn default() -> Self {
		Self::new()
	}
}

impl DrumDesigner {
	pub fn new() -> Self {
		let params = Parameters::new(&INFO);
		Self {
			rate: 48_000.0,
			voices: [Voice::silent(); VOICES],
			count: 0,
			fade_samples: 192,
			perc: Percussion::default(),
			perc_rng: Rng::new(1),
			perc_left: 0,
			triggers: [0; N_READINGS],
			performance: Performance::new(&params),
			room: Room::default(),
			room_level: Smoother::new(params.get(Param::Room as usize) * 0.01),
			tone: Smoother::new(tone_gain(params.get(Param::Tone as usize))),
			low: [0.0; 2],
			crossover: 0.0,
			gain: Smoother::new(db_to_gain(params.get(Param::Gain as usize))),
			params,
		}
	}

	fn trigger(&mut self, note: u8, velocity: f32) {
		let Some(group) = group(note) else { return };
		let velocity = velocity.min(1.0);
		let index = NOTE_TRIGGERS_START + usize::from(note - 35);
		let strike = Strike::new(
			note,
			velocity,
			self.rate,
			self.triggers[index],
			&self.params,
		);
		self.triggers[index] = self.triggers[index].wrapping_add(1);
		self.triggers[group] = self.triggers[group].wrapping_add(1);

		// Share the hand percussion models and their mute/open groups with
		// Drum Machine. The cross stick and vibraslap have their own models.
		if group == readings::DRUM_PERC && note != 58 {
			let p = &self.params;
			let db = p.get(Param::PercLevel as usize);
			let decay = p.get(Param::PercDecay as usize) * 0.01 * strike.time;
			// Kit tuning can add a second octave to the percussion control.
			// Keep the highest pitched partial below Nyquist in that range.
			let tune = p.get(Param::PercTune as usize) + strike.tune;
			let upper = match note {
				54 => 7_200.0,
				75 => 5_250.0,
				80 | 81 => 6_216.0,
				_ => 0.0,
			};
			let params = PercParams {
				tune: if upper > 0.0 {
					tune.min(12.0 * (0.46 * self.rate / upper).log2())
				} else {
					tune
				},
				decay,
				level: if db <= -60.0 { 0.0 } else { db_to_gain(db) },
			};
			self.perc_rng = strike.noise.fixed;
			// Compensate for the short slap and shaker attacks and the
			// unusually long, high ring of the open triangle.
			let trim = match note {
				62 => 1.18,
				69 | 70 => 1.03,
				81 => 0.25,
				_ => 0.68,
			};
			self.perc
				.trigger(note, strike.gain * trim, params, self.rate);
			self.perc_left = self.perc_left.max((2.6 * decay * self.rate).ceil() as u32);
			return;
		}

		// Let old strokes fade in their own slots. A kick retrigger replaces
		// the previous low end, and all three articulations share one hi-hat.
		for v in &mut self.voices[..self.count] {
			let choke = match group {
				readings::DRUM_HATS => matches!(v.note, 42 | 44 | 46),
				readings::DRUM_KICK => matches!(v.note, 35 | 36),
				_ => false,
			};
			if choke {
				v.left = v.left.min(self.fade_samples);
			}
		}

		let slot = if self.count < VOICES {
			self.count += 1;
			self.count - 1
		} else {
			self.voices
				.iter()
				.enumerate()
				.min_by_key(|(_, v)| v.left)
				.map_or(0, |(i, _)| i)
		};
		let touch = self
			.performance
			.strike(note, velocity, self.rate, strike.noise.take);
		self.voices[slot] = Voice::strike(strike, group, &self.params, touch);
	}

	fn stop(&mut self) {
		self.performance.clear_hits();
		for v in &mut self.voices[..self.count] {
			v.left = v.left.min(self.fade_samples);
		}
		self.perc.stop_all(self.rate);
	}

	fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
		self.performance.advance(left.len());
		let fade = 1.0 / self.fade_samples as f32;
		for (l, r) in left.iter_mut().zip(right) {
			let (mut a, mut b) = if self.perc_left > 0 {
				self.perc_left -= 1;
				self.perc.tick(&mut self.perc_rng, self.rate)
			} else {
				(0.0, 0.0)
			};
			let mut i = 0;
			while i < self.count {
				let v = &mut self.voices[i];
				let (x, y) = v.tick(fade);
				a += x;
				b += y;
				if v.left == 0 {
					self.count -= 1;
					self.voices.swap(i, self.count);
				} else {
					i += 1;
				}
			}
			let (wet_l, wet_r) = self.room.tick(0.5 * (a + b));
			let room = self.room_level.tick();
			let tone = self.tone.tick();
			let gain = self.gain.tick();
			let shape = |x: f32, low: &mut f32| {
				*low = flush(*low + self.crossover * (x - *low));
				soften((x + (tone - 1.0) * (x - *low)) * gain)
			};
			*l = shape(a + room * wet_l, &mut self.low[0]);
			*r = shape(b + room * wet_r, &mut self.low[1]);
		}
	}
}

impl Processor for DrumDesigner {
	fn info(&self) -> &'static DeviceInfo {
		&INFO
	}

	fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
		self.rate = sample_rate.max(8_000.0);
		self.fade_samples = (self.rate * 0.004).round() as u32;
		self.performance.prepare(self.rate);
		self.room.prepare(self.rate);
		self.crossover = 1.0 - (-TAU * 2_500.0 / self.rate).exp();
		self.room_level.prepare(self.rate, 12.0);
		self.tone.prepare(self.rate, 12.0);
		self.gain.prepare(self.rate, 12.0);
		self.reset();
	}

	fn set_param(&mut self, index: usize, value: f32) {
		let Some(value) = self.params.set(&INFO, index, value) else {
			return;
		};
		if index == Param::Gain as usize {
			self.gain.set_target(db_to_gain(value));
		} else if index == Param::Room as usize {
			self.room_level.set_target(value * 0.01);
		} else if index == Param::Tone as usize {
			self.tone.set_target(tone_gain(value));
		} else if (Param::Hands as usize..=Param::Rebound as usize).contains(&index) {
			self.performance.set_param(index, value);
		}
	}

	fn process(
		&mut self,
		left: &mut [f32],
		right: &mut [f32],
		events: &[MidiEvent],
		_transport: &Transport,
	) {
		for (start, end, event) in event_spans(left.len().min(right.len()), events) {
			self.render(&mut left[start..end], &mut right[start..end]);
			match event {
				Some(&MidiEvent::NoteOn {
					pitch, velocity, ..
				}) if velocity > 0.0 => self.trigger(pitch, velocity),
				Some(
					MidiEvent::AllNotesOff { .. }
					| MidiEvent::ControlChange {
						controller: cc::ALL_NOTES_OFF,
						..
					},
				) => self.stop(),
				Some(MidiEvent::ControlChange {
					controller: cc::ALL_SOUND_OFF,
					..
				}) => {
					self.count = 0;
					self.performance.clear_hits();
					self.perc.reset();
					self.perc_left = 0;
					self.room.reset();
					self.low = [0.0; 2];
				}
				_ => {}
			}
		}
	}

	fn reset(&mut self) {
		self.count = 0;
		self.perc.reset();
		self.perc_left = 0;
		self.perc_rng = Rng::new(1);
		self.triggers.fill(0);
		self.performance.reset();
		self.room.reset();
		self.room_level.snap();
		self.low = [0.0; 2];
		self.tone.snap();
		self.gain.snap();
	}

	fn readings(&self, out: &mut [f32]) -> usize {
		for (dst, count) in out.iter_mut().zip(self.triggers) {
			*dst = (count & 0x00ff_ffff) as f32;
		}
		out.len().min(N_READINGS)
	}

	fn tail_seconds(&self) -> f32 {
		use Param::*;
		let ms = |id: Param| self.params.get(id as usize);
		let longest = [
			KickDecay,
			SnareDecay,
			SnareWireDecay,
			RimDecay,
			HatDecay,
			HatOpenDecay,
			TomDecay,
			CymDecay,
			ClapDecay,
		]
		.into_iter()
		.map(ms)
		.fold(15.0 * ms(PercDecay), f32::max);
		// Up to 18% strike variation, 100 dB decay and room return.
		longest * 0.002 + 0.35
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::util::gain_to_db;

	const RATE: f32 = 48_000.0;

	fn on(pitch: u8, velocity: f32, offset: u32) -> MidiEvent {
		MidiEvent::NoteOn {
			pitch,
			velocity,
			offset,
		}
	}

	fn kit(params: &[(&str, f32)]) -> DrumDesigner {
		let mut kit = DrumDesigner::new();
		for &(id, value) in params {
			let i = INFO.param_index(id).unwrap();
			assert_eq!(INFO.params[i].clamp(value), Some(value), "{id}");
			kit.set_param(i, value);
		}
		kit.prepare(RATE, 48_000);
		kit
	}

	fn play(kit: &mut DrumDesigner, n: usize, events: &[MidiEvent]) -> (Vec<f32>, Vec<f32>) {
		let mut l = vec![f32::NAN; n];
		let mut r = l.clone();
		kit.process(&mut l, &mut r, events, &Transport::default());
		assert!(l.iter().chain(&r).all(|s| s.is_finite() && s.abs() <= 0.78));
		(l, r)
	}

	fn rms(samples: &[f32]) -> f32 {
		(samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
	}

	#[test]
	fn touch_parameters_follow_the_original_kit_controls() {
		assert_eq!(INFO.params[54].id, "gain");
		for (i, id) in ["hands", "position", "rebound"].into_iter().enumerate() {
			let p = &INFO.params[55 + i];
			assert_eq!(
				(p.id, p.unit, p.min, p.max, p.default),
				(id, "%", 0.0, 100.0, 0.0)
			);
		}
	}

	// Recorded before Hands, Position and Rebound. The exact bits depend on libm.
	#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
	#[test]
	fn legacy_strokes_are_bit_identical() {
		let events = [36, 42, 38, 42, 40, 46, 37, 44, 38, 38, 45, 50, 36, 51, 42]
			.into_iter()
			.enumerate()
			.map(|(i, note)| on(note, if i % 3 == 0 { 0.26 } else { 0.9 }, i as u32 * 1_103))
			.collect::<Vec<_>>();
		let mut kit = kit(&[("variation", 61.0), ("room", 24.0)]);
		let (l, r) = play(&mut kit, 24_000, &events);
		let mut hash = 0xcbf2_9ce4_8422_2325_u64;
		for x in l.iter().chain(&r) {
			for byte in x.to_le_bytes() {
				hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
			}
		}
		assert_eq!(hash, 0xf730_412f_d503_2b8f, "{hash:#x}");
	}

	#[test]
	fn gm_notes_are_audible_and_counted_by_voice_and_key() {
		let mut kit = kit(&[]);
		let mut out = [0.0; readings::MAX];
		for pitch in 0..=127 {
			assert_eq!(plays(pitch), (35..=81).contains(&pitch));
			kit.reset();
			let (l, r) = play(&mut kit, 2_400, &[on(pitch, 0.0, 0), on(pitch, 0.9, 17)]);
			assert!(l[..17].iter().chain(&r[..17]).all(|s| *s == 0.0));
			let peak = l.iter().chain(&r).fold(0.0_f32, |p, x| p.max(x.abs()));
			let n = kit.readings(&mut out);
			assert_eq!(n, N_READINGS);
			if let Some(group) = group(pitch) {
				assert!(peak > 0.02, "GM {pitch} too quiet at {peak}");
				assert_eq!(out[group], 1.0);
				assert_eq!(out[NOTE_TRIGGERS_START + usize::from(pitch - 35)], 1.0);
				assert_eq!(out[..n].iter().sum::<f32>(), 2.0);
			} else {
				assert_eq!(peak, 0.0);
				assert_eq!(out[..n].iter().sum::<f32>(), 0.0);
			}
		}
		play(&mut kit, 2, &[on(37, 0.9, 0), on(37, 0.8, 1)]);
		assert_eq!(kit.readings(&mut out[..8]), 8);
		assert_eq!(out[RIM], 2.0);
	}

	#[test]
	fn ghost_stroke_has_a_softer_onset_darker_wires_and_quicker_release() {
		let mut kit = kit(&[("variation", 0.0), ("room", 0.0)]);
		let (ghost, _) = play(&mut kit, 9_600, &[on(38, 0.24, 0)]);
		kit.reset();
		let (accent, _) = play(&mut kit, 9_600, &[on(38, 1.0, 0)]);
		let body = |s: &[f32]| rms(&s[144..1_104]);
		let onset = |s: &[f32]| rms(&s[..24]) / body(s);
		let tail = |s: &[f32]| rms(&s[4_800..]) / body(s);
		let edge = |s: &[f32]| {
			let diff = s[144..1_104]
				.windows(2)
				.map(|w| (w[1] - w[0]).powi(2))
				.sum::<f32>();
			(diff / 959.0).sqrt() / body(s)
		};
		assert!(body(&ghost) > 0.005 && body(&ghost) < 0.3 * body(&accent));
		assert!(onset(&ghost) < 0.6 * onset(&accent));
		assert!(tail(&ghost) < 0.55 * tail(&accent));
		assert!(edge(&ghost) < 0.96 * edge(&accent));
	}

	#[test]
	fn stroke_sequence_is_per_key_and_keeps_midi_offsets() {
		let pair = |variation: f32, seed: f32, extra: bool| {
			let mut kit = kit(&[("room", 0.0), ("variation", variation), ("seed", seed)]);
			let mut events = vec![on(42, 0.75, 43)];
			if extra {
				events.push(on(37, 0.8, 9_400));
			}
			events.push(on(42, 0.75, 24_043));
			let (s, _) = play(&mut kit, 32_000, &events);
			assert!(s[..43].iter().all(|x| *x == 0.0));
			assert_ne!(s[43], 0.0);
			assert_eq!(s[24_042], 0.0);
			assert_ne!(s[24_043], 0.0);
			(s[43..4_843].to_vec(), s[24_043..28_843].to_vec())
		};
		let flat = pair(0.0, 0.0, false);
		assert_eq!(flat.0, flat.1);
		assert_eq!(flat, pair(0.0, 145.0, false));
		let varied = pair(80.0, 145.0, false);
		assert_ne!(varied.0, varied.1);
		assert_eq!(varied, pair(80.0, 145.0, true));
		assert_ne!(varied, pair(80.0, 146.0, true));
	}

	#[test]
	fn hands_alternate_contact_at_fixed_velocity_and_exact_offsets() {
		for pitch in [38, 42] {
			let mut kit = kit(&[
				("hands", 100.0),
				("variation", 0.0),
				("tone", 50.0),
				("room", 0.0),
				("snare_decay", 60.0),
				("snare_wire_decay", 55.0),
			]);
			let offsets = [37, 9_637, 19_237, 28_837];
			let notes = offsets.map(|i| on(pitch, 0.6, i as u32));
			let (l, _) = play(&mut kit, 36_000, &notes);
			let levels = offsets.map(|i| {
				assert_eq!(l[i - 1], 0.0);
				assert_ne!(l[i], 0.0);
				rms(&l[i..i + 480])
			});
			let [a, b, c, d] = levels;
			assert!(a.min(c) > b.max(d) * 1.08, "GM {pitch}: {levels:?}");
		}
	}

	#[test]
	fn position_redistributes_head_modes_and_darkens_hat_contact() {
		for pitch in [38, 45] {
			let modes = |position| {
				let mut kit = kit(&[("variation", 0.0), ("position", position)]);
				kit.trigger(pitch, 0.32);
				let v = &mut kit.voices[0];
				(v.head.amp.tick(), v.body[1].x, v.body[2].x, v.head.step)
			};
			let centre = modes(0.0);
			let edge = modes(100.0);
			assert!(edge.0 < 0.8 * centre.0);
			assert!(edge.1 > 1.3 * centre.1);
			assert!(edge.2 < 0.0 && centre.2 > 0.0);
			assert_eq!(centre.3, edge.3);
		}
		let brightness = |position| {
			let mut kit = kit(&[("variation", 0.0), ("position", position), ("room", 0.0)]);
			let (l, _) = play(&mut kit, 1_200, &[on(42, 0.85, 0)]);
			let diff = l.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum::<f32>();
			diff / l.iter().map(|x| x * x).sum::<f32>()
		};
		let tip = brightness(0.0);
		let edge = brightness(100.0);
		assert!(edge < 0.9 * tip, "hat edge {edge}, tip {tip}");
	}

	#[test]
	fn rebound_tracks_gap_velocity_and_articulation_on_the_same_surface() {
		for (pitch, related, level) in [(38, 40, "snare_level"), (42, 46, "hat_level")] {
			// Mute the first strike to measure only the second, even for flams.
			let repeat = |amount, first, velocity, gap| {
				let mut kit = kit(&[
					("rebound", amount),
					("variation", 0.0),
					("room", 0.0),
					(level, -60.0),
					("kick_level", -60.0),
				]);
				play(&mut kit, gap, &[on(first, velocity, 0)]);
				kit.set_param(INFO.param_index(level).unwrap(), -6.0);
				play(&mut kit, 2_400, &[on(pitch, 0.55, 0)]).0
			};
			let fresh = repeat(100.0, pitch, 0.0, 2_400);
			assert_eq!(fresh, repeat(0.0, pitch, 1.0, 2_400));
			assert_eq!(fresh, repeat(100.0, 36, 1.0, 2_400));
			assert_eq!(fresh, repeat(100.0, pitch, 1.0, 48_000));
			let change = |first, velocity, gap| {
				let hit = repeat(100.0, first, velocity, gap);
				let diff = hit
					.iter()
					.zip(&fresh)
					.map(|(x, y)| (x - y).powi(2))
					.sum::<f32>();
				(diff / hit.len() as f32).sqrt() / rms(&fresh)
			};
			let close = change(pitch, 1.0, 2_400);
			assert!(close > 0.08, "GM {pitch}: {close}");
			assert!(change(related, 1.0, 2_400) > 0.08);
			assert!(change(pitch, 0.2, 2_400) < 0.6 * close);
			assert!(change(pitch, 1.0, 14_400) < 0.6 * close);
			if pitch == 42 {
				// At 600 ms only the open plates still carry motion.
				assert_eq!(fresh, repeat(100.0, 42, 1.0, 28_800));
				assert!(change(46, 1.0, 28_800) > 0.01);
			}
		}
	}

	#[test]
	fn touch_is_seeded_and_repeatable_across_resets_and_block_sizes() {
		let notes = [
			on(38, 0.88, 157),
			on(42, 0.64, 157),
			on(40, 0.35, 1_701),
			on(46, 0.72, 2_300),
			on(44, 0.6, 3_540),
			on(42, 0.4, 4_032),
		];
		let mut kit = kit(&[
			("variation", 0.0),
			("hands", 60.0),
			("position", 55.0),
			("rebound", 75.0),
		]);
		let (l, r) = play(&mut kit, 7_200, &notes);
		kit.reset();
		for start in (0..7_200).step_by(113) {
			let end = (start + 113).min(7_200);
			let block: Vec<_> = notes
				.iter()
				.filter(|e| (start..end).contains(&(e.offset() as usize)))
				.map(|e| e.with_offset(e.offset() - start as u32))
				.collect();
			let (a, b) = play(&mut kit, end - start, &block);
			assert_eq!(a, l[start..end]);
			assert_eq!(b, r[start..end]);
		}
		kit.reset();
		kit.set_param(Param::Seed as usize, 72.0);
		let (other, _) = play(&mut kit, 7_200, &notes);
		assert_ne!(other, l);
	}

	#[test]
	fn closed_and_pedal_hats_choke_the_open_hat_without_an_abrupt_cut() {
		let mut kit = kit(&[("room", 0.0), ("hat_open_decay", 1_000.0)]);
		let (open, _) = play(&mut kit, 9_600, &[on(46, 1.0, 0)]);
		assert!(rms(&open[5_000..]) > 0.005);
		for pitch in [42, 44] {
			kit.reset();
			let (cut, _) = play(&mut kit, 9_600, &[on(46, 1.0, 0), on(pitch, 0.0001, 2_400)]);
			assert_eq!(&cut[..2_400], &open[..2_400]);
			assert!(rms(&cut[2_400..2_448]) > 0.6 * rms(&open[2_400..2_448]));
			assert!(rms(&cut[3_000..]) < 0.0001);
		}
	}

	#[test]
	fn room_has_delayed_stereo_reflections_and_clears_on_reset() {
		let mut kit = kit(&[("room", 100.0)]);
		let (l, r) = play(&mut kit, 16_000, &[on(36, 1.0, 0)]);
		assert_eq!(l[..240], r[..240]);
		assert_ne!(l[300..800], r[300..800]);
		kit.reset();
		let (l, r) = play(&mut kit, 16_000, &[]);
		assert!(l.iter().chain(&r).all(|s| *s == 0.0));
	}

	#[test]
	fn each_control_changes_its_sound() {
		for param in INFO.params {
			let pitch = match param.id.split('_').next().unwrap() {
				"kick" => 36,
				"clap" => 39,
				"hat" if param.id == "hat_open_decay" => 46,
				"hat" => 42,
				"tom" => 47,
				"cym" => 51,
				"rim" => 37,
				"perc" => 63,
				_ => 38,
			};
			let event = [on(pitch, 0.92, 0), on(pitch, 0.52, 2_400)];
			let (reference, _) = play(&mut kit(&[]), 4_800, &event);
			let (changed, _) = play(&mut kit(&[(param.id, param.max)]), 4_800, &event);
			let energy = reference
				.iter()
				.zip(changed)
				.map(|(a, b)| (a - b).powi(2))
				.sum::<f32>();
			assert!(energy > 1e-4, "{} had no effect", param.id);
		}
	}

	#[test]
	fn isolated_head_follows_fine_tuning_and_damping() {
		let head = |tune, damping| {
			let mut kit = kit(&[
				("variation", 0.0),
				("room", 0.0),
				("tone", 50.0),
				("kick_sweep", 0.0),
				("kick_beater", 0.0),
				("kick_body", 0.0),
				("kick_decay", 1_000.0),
				("kick_damping", damping),
				("tune", tune),
			]);
			play(&mut kit, 14_400, &[on(36, 1.0, 0)]).0
		};
		let frequency = |s: &[f32]| {
			let mut up = s
				.windows(2)
				.enumerate()
				.filter_map(|(i, w)| (w[0] <= 0.0 && w[1] > 0.0).then_some(i));
			let start = up.next().unwrap();
			10.0 * RATE / (up.nth(9).unwrap() - start) as f32
		};
		let open = head(0.0, 0.0);
		assert!((frequency(&open) - 52.0).abs() < 0.02);
		assert!((frequency(&head(0.5, 0.0)) - 53.524).abs() < 0.02);
		assert!(rms(&head(0.0, 100.0)[12_000..]) < 0.25 * rms(&open[12_000..]));
	}

	// Compare the first 150 ms of isolated hits with the 48 kHz K-weighting
	// used for drum library calibration (tools/drum-kits/kitgen.py).
	fn hit_db(kit: &mut DrumDesigner, pitch: u8) -> f32 {
		kit.reset();
		let (l, r) = play(kit, 7_200, &[on(pitch, 1.0, 0)]);
		let shelf = BiquadCoeffs {
			b0: 1.535_124_9,
			b1: -2.691_696_2,
			b2: 1.198_392_9,
			a1: -1.690_659_3,
			a2: 0.732_480_76,
		};
		let hp = BiquadCoeffs {
			b0: 1.0,
			b1: -2.0,
			b2: 1.0,
			a1: -1.990_047_5,
			a2: 0.990_072_25,
		};
		let mut a = Biquad::default();
		let mut b = Biquad::default();
		let mut power = 0.0;
		for (x, y) in l.iter().zip(r) {
			power += b.process(&hp, a.process(&shelf, 0.5 * (x + y))).powi(2);
		}
		gain_to_db((power / l.len() as f32).sqrt())
	}

	#[test]
	fn preset_balance() {
		let presets = crate::factory_presets(INFO.id);
		assert_eq!(presets[0].name, "Warm Break");
		let live = presets.iter().find(|p| p.name == "Live Pocket").unwrap();
		for control in ["hands", "position", "rebound"] {
			assert!(live.params.iter().any(|&(id, v)| id == control && v > 0.0));
		}
		for patch in presets {
			let mut kit = kit(patch.params);
			let kick = hit_db(&mut kit, 36);
			assert!(
				(-19.0..-11.0).contains(&kick),
				"{} kick {kick:.1} dB",
				patch.name
			);
			// Leave room for genre voicing, e.g. a lighter snare and louder
			// congas in Courtyard, but keep the hats under the backbeat.
			for (note, range) in [
				(38, -8.0..2.0),
				(39, -8.0..1.0),
				(37, -13.0..-4.0),
				(42, -17.0..-6.0),
				(44, -21.0..-9.0),
				(46, -18.0..-6.0),
				(49, -14.0..-5.0),
				(51, -16.0..-6.0),
				(45, -8.0..0.0),
				(63, -11.0..0.0),
				(70, -21.0..-7.0),
				(81, -20.0..-8.0),
			] {
				let db = hit_db(&mut kit, note) - kick;
				assert!(
					range.contains(&db),
					"{} GM {note} at {db:.1} dB relative to kick",
					patch.name
				);
			}
		}
	}
}
