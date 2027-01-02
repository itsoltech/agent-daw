# cadenza-dsp — contract

Moved from CLAUDE.md (kept in sync with the code: update it when the contract changes).

```rust
pub enum DeviceRole { Instrument, Effect }
pub struct ParamInfo { id: &'static str, name: &'static str, min: f32, max: f32, default: f32,
	unit: &'static str, description: &'static str }
pub struct DeviceInfo { id: &'static str, name: &'static str, role: DeviceRole,
	description: &'static str /* written for an AI choosing devices */, params: &'static [ParamInfo] }
pub enum MidiEvent { NoteOn { offset: u32, pitch: u8, velocity: f32 }, NoteOff { offset: u32, pitch: u8 }, AllNotesOff { offset: u32 },
	ControlChange { offset, controller: u8, value: f32 /* 0..1 */ }, PitchBend { offset, value: f32 /* -1..1 */ }, ChannelPressure { offset, value: f32 },
	NoteBend { offset, pitch: u8, semitones: f32 }, NoteExpression { offset, pitch: u8, kind: NoteExpressionKind, value: f32 } }
// offset()/with_offset()/is_note(); `cc::{MOD_WHEEL, SUSTAIN, ALL_SOUND_OFF, RESET_ALL_CONTROLLERS, ALL_NOTES_OFF}`
pub struct Transport { pub bpm: f64, pub playing: bool, pub beat_position: f64,
	time_sig_numerator: u16, time_sig_denominator: u16, bar_start: f64 /* quarters */, bar_number: i32 } // Default = 4/4
pub trait Processor: Send {
	fn info(&self) -> &'static DeviceInfo;
	fn prepare(&mut self, sample_rate: f32, max_block: usize);
	fn set_param(&mut self, index: usize, value: f32);   // plain value, clamp internally
	fn process(&mut self, left: &mut [f32], right: &mut [f32], events: &[MidiEvent], transport: &Transport);
	fn reset(&mut self);
	fn latency(&self) -> u32 { 0 }
	fn tail_seconds(&self) -> f32 { 0.0 }
	fn save_state/load_state, presets() -> Vec<PresetInfo>, load_preset(key)  // non-realtime
	fn has_sidechain(&self) -> bool; fn set_sidechain(&mut self, l, r)        // key for the next block only
	fn aux_output_count(&self) -> usize; fn aux_output(&self, i) -> Option<(&[f32], &[f32])> // last block
}
pub fn registry() -> &'static [&'static DeviceInfo];
pub fn create(id: &str) -> Option<Box<dyn Processor>>;
pub fn factory_presets(id: &str) -> &'static [FactoryPreset { name, category /* PRESET_CATEGORIES or "" */, description, params,
	zones: &[FactoryZone], modulators: &[PresetModulator { source: Lfo{..} | Envelope{..}, targets }] }];
	fn set_zones(&mut self, zones: Vec<Zone>) -> bool  // sample built-ins; non-realtime, after prepare
pub trait SampleData: Send + Sync { sample_rate, num_channels, channel(i) -> &[f32] } // Arc<dyn SampleData> per zone
```
The [production inserts](../production-tools.md#five-insert-effects) are `transient_shaper`,
`rate_reducer`, `amp_cab`, `multiband_saturator` and `resonant_saturator`. Each has six
factory presets. The resonant feedback loop is local to the processor.

## Poly Synth

`factory_presets("poly_synth")` returns 250 patches as one static slice. The first
93 keep their names and indices in `presets/poly_synth.rs`. The next 157 come from
`presets/electronic.rs`. Both banks use the same 12 `SYNTH_CATEGORIES` (Bass, 808,
Lead, Pluck, Keys, Bell, Pad, Choir, Strings, Brass, Arp, FX). Of the 250 patches,
113 have modulators. Keep artist, song and brand names out of preset text.
`engine::factory::apply_preset` replaces the parameters and modulators and
clears the Custom slot. Omitted parameters return to their defaults. The Arp
category describes a sound. The [track arpeggiator](cadenza-model.md#track-arpeggiator)
belongs to the track and survives preset changes.

`engine/tests/preset_library.rs` renders a phrase for each category. The target is
−15 to −10 LUFS maximum momentary loudness, with quieter patches allowed if they
peak at or above −2.5 dBTP. The ceiling is −1 dBTP. For patches with modulators,
the test also compares the render with modulation removed. Set
`CADENZA_PRESET_AUDITION_DIR` and run the ignored `audition_presets` test for WAVs.
The [preset library](../design/synth-preset-library.md) lists both banks by category.

The synth plays 16 polyphonic notes. `unison` stacks 1–16 copies of the oscillator
pair **per note**. Copies span `unison_detune` cents with equal-power panning and
gain scaled by `1 / sqrt(count)`. Parameter indices 0–27 stay in place.
Version 0.8.0 appends nine controls at indices 28–36.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `unison_width` | 100% | Scales the stereo difference from mono (0%) to full width (100%) while preserving the mono sum. |
| `phase_spread` | 0% | Start-phase variation per attack, up to a full cycle at 100%. Zero keeps the original offsets for copies 1–4. |
| `filter_mode` | 0 | 0 low-pass, 1 high-pass, 2 band-pass, 3 Formant, 4 Comb. |
| `pitch_env` | 0 st | Initial pitch offset of both oscillators, −48 to +48 semitones. A positive offset falls towards the note. |
| `pitch_decay` | 120 ms | Time for the pitch offset to fall to 0.1% of its initial value, 1–5000 ms. |
| `mono` | 0 | 1 follows the last pressed key and returns to the most recently pressed key still held on release. |
| `legato` | 0 | In mono, 1 connects overlapping distinct notes without restarting the amp, filter or pitch envelopes. |
| `drift` | 0% | Slow pitch variation per voice. At 100% the range is ±10 cents. |
| `variation` | 0% | Varies gain, oscillator balance, cutoff and envelope attack and release per strike (0–100%). |

`Variation::strike` uses the key and its attack count. Both oscillators and all
unison copies share the result. Mono legato keeps it until the next attack.
At 100%, gain varies by up to 8%, attack by 18% and release by 10% for both
envelopes. The oscillator mix moves by at most two percentage points and stays
fixed at either extreme. Cutoff moves by up to 1.5 semitones (0.06 for Comb).
Pitch, MIDI timing and input velocity stay intact. Reset restarts the counters.
With Variation enabled it also restarts the noise sequence. Zero disables variation.
Selected electronic presets opt in.

When the same key reuses a sounding voice, a fast attack or a velocity change
can cause an abrupt gain step. Poly Synth smooths the transition over 1 ms
from the actual preceding gain, bounded by the running envelope. Fresh
attacks, legato and MIDI positions retain their existing timing.

With `glide` above zero, connected mono notes slide from the current pitch,
including when a new note interrupts a slide. A repeated key gets a fresh
attack. Pitch sweeps and mono slides update tuning at audio rate. Polyphonic
glide starts from the previous note. Each voice's drift affects both
oscillators together. Drift and phase spread repeat on reset and leave the
noise generator's sequence alone.

`filter_slope` selects one stage (0) or two (1). Low-pass and high-pass roll
off at 12 or 24 dB/octave, band-pass at 6 or 12 dB/octave per side. Formant
combines three parallel bands at 0.5, 1 and 2.3 times the middle frequency,
set by Cutoff. Comb uses a fractional delay tuned to Cutoff. Resonance raises
feedback from 0.28 to 0.88. Each voice allocates the delay in `prepare`.
`poly_synth_filter_mode_response_db` models all five responses for the editor.
`poly_synth_filter_response_db` remains the low-pass entry point.

Both oscillators select Wavetable with `oscN_wave = 4`. The smoothed
`oscN_position` (0–1) morphs between frames of `oscN_table`. Other waveforms
ignore these two parameters. The 16 built-in table IDs are stable and zero-based.

| IDs | Tables in order |
| --- | --- |
| 0–4 | Basic, PWM, Formant, Harmonics, Digital |
| 5–9 | Sub Drive, Reese, Growl, Acid, Wavefold |
| 10–15 | FM Bell, Pluck, Glass, Brass, Air, Comb Saw |

`PolySynth::new` initializes `util::wavetable::tables()` once per process off the
audio thread. Each built-in table has 32 frames. Harmonic truncation gives ten mipmap
levels from 512 harmonics down to one. Levels above a table's bandwidth share its
full-band cycles. Playback interpolates samples and frames linearly and selects
a level per oscillator copy, including during upward pitch sweeps.
`response::wavetable_frame` draws from the same data. MCP `get_device_info`
lists the built-in indices, names and morph descriptions in `wavetables`.

Table 16 selects the instrument's [Custom slot](cadenza-model.md#custom-wavetable).
Both oscillators share the imported cycles and keep separate position controls.
A second import replaces the slot for both oscillators. The
[WAV importer](cadenza-engine.md#electronic-production-tools) keeps up to
32 representative cycles from the source. `util::wavetable::user_table`
removes DC, rejects cycles with no usable harmonics, then builds the mipmaps
off the audio thread. It expands shorter sets to 32 frames by interpolation,
preserving the first and last cycles. A single cycle sounds the same at every
position.

## Volume Shaper

`volume_shaper` is a stereo insert with 12 factory presets (eight Beat and four
Sidechain). Both channels use the same gain. `p0` through `p16` are ordinary
automatable parameters at equal intervals, including independent endpoints.
Each is a linear gain from 0% (mute) to 100% (unity). `shape` (default 65%)
blends straight segments at 0% with monotone cubic Hermite interpolation at
100%, preserving each point. `depth` (default 85%) blends dry and shaped gains.
A 50% depth and a 0% point give a gain of 0.5.
`effects::volume_shaper::curve_gain(params, phase)` takes plain values in
`INFO` order and a phase in 0–1 inclusive. It returns gain after depth and before
click smoothing. `POINT_START` is 8 and `POINTS` is 17.

- Beat (`mode = 0`) follows the transport's quarter-note position and tempo.
  `sync` takes indices 1–12 of `delay_sync_steps()`. The default 9 is a quarter
  note and 12 is four quarter notes. The grid advances during stopped previews.
- Sidechain (`mode = 1`) starts a single pass on the sample where the larger
  absolute external channel reaches `threshold` (−60 to 0 dBFS, default −24).
  The detector re-arms after 8 ms below half the threshold amplitude. `hold`
  (0–500 ms, default 80) sets the minimum interval between triggers. Hits
  inside that interval are discarded. A new eligible hit restarts the curve
  even during a pass. `time` sets the duration (10–2000 ms, default 300).
  Between passes the target gain is unity. With no key, the detector receives
  silence and the insert passes the input at unity.

`smooth` (0–20 ms, default 1) is a causal one-pole gain smoother with zero added
latency. At zero, deliberate hard cuts remain possible. Continuous parameter
edits still glide with a 4 ms time constant. Switching modes or Beat divisions
resets the detector and starts a 4 ms gain transition. `set_sidechain` copies
into storage allocated in `prepare` for the next block only. `Listen::Key`
monitors the external channels. The four readings are maximum gain reduction
in the last block (positive dB), key level (dBFS, 20 dB fall in 300 ms), last
phase (−1 while idle) and the sidechain hit counter since reset. The preset
tests check each curve's gain bounds over one bar and use one external impulse
to exercise the keyed presets.

## Shared response functions and sample instruments

`response` module (device editor pictures, pure/allocation-light, reusing each processor's own
coefficient/shaping code so the picture and the sound cannot drift): `eq_response_db`/
`eq_band_response_db`/`EqBands` (7-band EQ magnitude), `poly_synth_filter_response_db`/
`sampler_filter_response_db` (`util::svf::svf_magnitude_db`: exact SVF transfer function),
`saturator_shape` (static waveshaping curve), `delay_sync_steps`/`delay_time_seconds`,
`compressor_curve_db`.
Sample instruments (phase 13): `sampler` (multi-zone; amp ADSR, SVF LP/HP/BP with its own ADSR,
velocity/key tracking, velocity sensitivity + curve, gate/one-shot, glide + mono legato,
transpose, polyphony 1..64) and `drum_sampler` (16 GM pads `instruments::drum_sampler::PADS`,
one-shot, choke groups, per-zone AD envelope, 8 extra stereo outputs = `Zone::output` 1..=8).
Shared playback in `instruments::sample_voice` (per-zone frame positions precomputed in
`set_zones`; forward/ping-pong loops with an equal-gain seam crossfade; reverse; round-robin and
velocity layers; stolen/choked voices fade 4-5 ms in spare slots), `util::interp`
(polyphase Blackman-windowed sinc with phase and cutoff interpolation,
shared kernels for stereo and exact integer reads at native speed), `util::pitch` (YIN
`detect_pitch`). `uses_samples(id)`; factory presets carry `FactoryZone`s naming files of the
factory sample folder (`factory_samples::*`); `FactoryZone` builders `vel(low, high)`, `rr(group)`,
`tune`, `attack`, `reversed`.

Both sampler constructors warm `SincTable::global` off the audio thread.
The anti-alias cutoff tracks playback ratios up to 8× and remains at that
limit for faster reads. At mild transpositions the FIR costs more CPU than
the previous cubic path. Ratios above 1.25× used to evaluate a separate
windowed-sinc kernel for every sample of each channel.

Both samplers call `sample_voice::select_zones` with the incoming pitch and velocity.
It selects every playable match in group zero and one playable match in map order
from each active round-robin group (1–128). Missing samples do not consume turns.
Each group advances independently. Both instruments start up to 32 simultaneous
layers per note, independently of the number of alternate takes in a group.
`reset` and `set_zones` clear the group counters and the Sampler's per-key strike counts.

`sampler` appends `variation` (index 22, 0–100%) and `vibrato` (index 23, 0–40 cents).
Both default to zero. `Performance::strike` derives a repeatable performance from
the played key and repetition count. All layers of one strike share it. Variation
changes gain, amp attack and release, filter cutoff, fine tuning and a brief pitch
offset at the attack. MIDI timing and velocity selection stay intact. Vibrato
starts after 180–300 ms, fades in over 320 ms and continues through release.
Its pitch offset adds to the mod wheel and pitch bends. The voice clock advances
every 16 samples independently of the host block size.

Drum kit library (`presets/drum_sampler.rs`, GENERATED by `tools/drum-kits/` (Python: drum lab
synthesis + cuts from CC0/CC-BY(-SA)/GPL/WTFPL recordings, `fetch_sources.sh`, `build.py`,
`calibrate.py`), design `docs/design/drum-kit-library.md`): 36 genre kits in `KIT_CATEGORIES`
(House, Techno, Dance, Trap, Hip-Hop, Reggaeton, Latin, Afro, Pop, Funk, Acoustic, Retro) + the two
synth kits (Retro), from 256 bundled samples `KIT_SAMPLES` (`assets/samples/*.flac` + `CREDITS.md`);
`PRESET_CATEGORIES` = `SYNTH_CATEGORIES` ++ `KIT_CATEGORIES` ++ [Guitar]. `drum_sampler::pad_layout(notes)`: a
non-pad GM note holding zones (congas, timbales...) takes over an unused pad (`TAKEOVER` order), used
by the processor's trigger counters and the editor (`drum_sampler_editor::kit_pads`); `pad_name`
names every GM note 35-81. `engine/tests/drum_kits.rs`: every sample credited/used/installed, each
kit's genre groove -16..-10 LUFS momentary (or peak-limited) and <= -1 dBTP; `CADENZA_KIT_AUDITION_DIR
... --ignored audition_kits` writes WAVs.
Other built-ins (`presets/instruments.rs`, `presets/effects.rs`): `drum_machine` 15 (genre
`KIT_CATEGORIES`), `electric_piano` 13. The effect preset counts include the Guitar banks
on `compressor` (16 total), `reverb` (15), `delay` (14), `chorus` (13) and `saturator` (12).
The remaining presets on those effects are ungrouped, as are the presets on `eq` (16),
`volume_shaper` (12), `gain` (11), `pitch_correct` (10), `limiter` (8), `guitar_amp` (7) and `wah` (6).
`guitar_amp` uses 4× oversampling and reports 12 samples of fixed latency, including the dry path.
`wah` uses a manual pedal, a stereo-linked envelope or an LFO with no added latency.

`sampler` has 53 presets in total. The 13 presets in `SYNTH_CATEGORIES` use a sine
multisample, 808 kit samples mapped chromatically from F1 or a reversed crash.
The 34 Acoustic and six Guitar presets in `presets/recordings.rs` use 838 bundled
FLACs. The [recorded MIDI ranges](../mixer.md#instrumenty-akustyczne) describe the
source pitches. `keymap` assigns keys 0–127 to the nearest recorded root,
with ties going to the lower root. All layers and takes of a root share its key range.
All recorded presets except Pipe Organ set Variation. Sustained woodwinds and brass,
Solo Violin and Bowed Bass also set Vibrato.

`articulated` assigns inclusive velocity bounds. Each lower layer ends at
`split.next_down()` so fractional velocities have no gaps or overlaps. Grand Piano
switches to Medium at 55/127 and Forte at 95/127. Upright Piano and Timpani switch
to Forte at 80/127.

Thirteen presets cycle recorded takes independently per root. Electric Guitar,
Electric Bass and Picked Bass have four takes per root. Archtop Guitar, Muted Guitar,
Pizzicato Violins, Pizzicato Cellos, Pizzicato Bass, Staccato Violins, Staccato Cellos,
Staccato Horn, Staccato Trumpet and Timpani have two takes per root and velocity layer.
Timpani shares the root's counter across its two layers. All thirteen play without
loops. Pipe Organ, sustained bowed strings, woodwinds and sustained brass use forward
loops with crossfades. A zone can supply its own loop points and crossfade.

Native sound design adds five independent IDs. Existing instrument IDs keep their own
processors and preset maps. `drum_designer` has 8 kits, plays GM 35–81, and publishes 8
group triggers followed by one per note in ascending order. `seed` and `variation` affect
the strike and never the event offset. `hybrid_synth` has 16 patches and 16 voices.
`vintage` has 9 patches with tape, vinyl and sampler modes. A zero mix preserves dry
samples. Noise and crackle default to zero. Processing uses prepared buffers.

`instrument_rack` has 9 patches and four fixed children with `synth_`, `ep_`, `sample_`
and `drum_` prefixes. It accepts a sampler zone map. Each macro adds two independently
ranged offsets in percent of the destinations' spans. Sum before clamping. Read stable
codes from `instruments::instrument_rack::macro_targets()`. Code zero disables a route.
Each layer has 128 consecutive codes with its first 32 reserved for strip controls.
Append new controls without reordering. The Rack exposes `sample_variation` at
macro target 311 and `sample_vibrato` at 312. No route can point back to a macro.

The DSP tests check parameter IDs and ranges, valid categories, unique preset names
and at least six presets per device. `engine/tests/builtin_presets.rs` checks that
the presets are audible and peak at or below -1 dBTP, including the Acoustic and Guitar
recordings. It tests effects on an electric piano part and verifies the recorded
velocity transitions for both pianos and Timpani.

Opt-in performance controls default to zero. Drum Designer adds `hands`, `position` and
`rebound`. Hybrid Synth adds `sympathy`, `action`, `key_off`, `pluck`, `palm_mute` and
`slide`. The two Rack patches Organic Drums and Room Keys expose those parameters through
the usual prefixes. `studio_room` has six presets. Its geometry produces discrete early
reflections, followed by a diffuse eight-line field. Use mix 100 on a send return.

## Performance controls and processor readings

[Humanize](cadenza-model.md#midi-humanize) uses the same `NoteBend` and
`NoteExpression` events as hand-drawn curves. `util::expression::Expression`
holds each key’s last value through release. Generated curves return to neutral
before note-off (zero bend and pressure, timbre 0.5).

Performance controls (`util::expression::Expression`): poly_synth, electric_piano and sampler
honor the sustain pedal (`VoiceSlot::key_up/pedal_up`: released keys keep sounding until pedal
up; AllNotesOff lifts it), pitch bend (±2 semitones), mod wheel (5.5 Hz vibrato up to ±0.5
st) and channel pressure (poly_synth/sampler: filter +24 st); drums ignore them. Plugins:
CLAP ports that accept MIDI get raw CC/bend/pressure bytes (`ControllerRoute::Midi`), CLAP-only
ports get per-note tuning/pressure expressions of the held keys (other CCs dropped); VST3
controllers become parameter changes through `IMidiMapping` (queried at instantiation, 128 =
pressure, 129 = bend); the sandbox shm carries them (EV_CC/EV_BEND/EV_PRESSURE). Live MIDI input
maps CC/bend/pressure to these events (`midi_io::input`).
T34 (all params appended, defaults bit-identical: `dsp::tests::new_params_at_their_defaults_keep_the_sound_bit_identical`
FNV hashes, Linux x86_64 only): `reverb` `duck` (0..24 dB) + `duck_release` = wet ducked by a 5 ms-attack peak follower
on the dry input or the sidechain (the reverb is keyable; `reverb_duck_db`: 0 below -40 dBFS, full from -10), reading
`GAIN_REDUCTION_DB` = duck dB. `delay` `taps` 1..4 + `tap_spread` + `tap{2,3,4}_level/_pan`: extra read heads on the same
lines at time x (1 + (n-1) x spread), balance-panned, repeating with the line feedback (ping-pong: each tap reads both
bouncing lines); `response::delay_taps` is shared with the editor. `limiter` `oversample` 0/1/2 = 1x/2x/4x: polyphase
Kaiser FIR up/down (`OS_TAPS` 32 per phase, +32 samples latency via `latency()`, `limiter_latency_samples`), the same
gain path + 4x true-peak detector at the high rate; every mode preallocated. `param_changes_latency(device, param)`
(limiter oversample): `Player::set_live_param` returns false and `live::diff` reloads, so PDC is recompiled.
The built-in `compressor` has a sidechain input (detector keyed by it when set); readings `GAIN_REDUCTION_DB`,
`KEY_LEVEL_DB` (detector key, instant peak + 20 dB/300 ms fall). Listen (phase T27): `Processor::set_listen(Listen
{ Off | Key | Band(u8) }) -> bool` (default no-op, realtime, monitoring only, not state): compressor `Key` = output the
detector signal; `eq` `Band(b)` = the input isolated (`eq::listen_coeffs`: bell = 0 dB band-pass at freq/Q, shelves =
24 dB/oct LP/HP at the corner, HP/LP bands = what they cut). `reverb` `freeze` param (1 = lossless loop: unit gains,
no damping, input muted; 50 ms glide; tail_seconds unchanged).
Key filter + dynamic EQ (T30): compressor `key_hp` (20 = off ..10 kHz) / `key_lp` (100..20000 = off), 12 dB/oct on
the detector only (own input or sidechain; Listen Key hears it filtered), `compressor::key_filter_coeffs` shared with
`response::compressor_key_response_db`. `eq`: shelves + peaks get `<band>_dyn` (0/1), `_threshold` (dB, -24),
`_ratio` (3) + shared `dyn_attack`/`dyn_release` (params 18..34, appended: old projects unchanged, defaults
bit-identical); law: band at 0 dB below threshold, above it moves toward its gain by `over * (1 - 1/ratio)` (6 dB knee,
the compressor's gain computer), never past it (gain = depth); detector = the band's listen filter of the input, or
the sidechain (`eq` now `has_sidechain`). Readings `EQ_BAND_GAIN_DB_START..+EQ_BANDS` = each band's gain now;
`response::{EqBands::with_offsets, eq_response_with_offsets_db, dynamic_band_gain(_at), dynamic_param_indices}`.
Mid/side EQ (T31): every `eq` band has `<band>_ms` (`hp_ms`..`lp_ms`, params 35..41, 0 stereo | 1 mid | 2 side;
appended, defaults bit-identical). Only while some band is not stereo the EQ encodes M = (L+R)/2, S = (L-R)/2 (stereo
bands filter both, mid/side bands one) and decodes; switching domains resets the filter states; a mid/side dynamic
band detects on its channel; Listen on a mid/side band hears only that channel. `response::{EqChannel,
channel_param_index}`, `EqBands::{channel, uses_mid_side, channel_response_db(side, f)}`.
`drum_machine` plays every GM percussion note 35-81 (phase 18b): kit, cymbals (china, splash,
ride bell) and synthesized hand percussion in `instruments::percussion` (rim, tambourine,
cowbell, bongos, congas, timbales, agogo, cabasa, shaker, whistles, guiro, claves, woodblocks,
cuica, triangle; 8-voice pool, choke pairs; params `perc_tune/perc_decay/perc_level`);
`drum_machine::plays(note)` drives the MCP silent-lane warnings.
`drum_sampler` publishes one note-on counter per pad of `PADS` (`readings::DRUM_PAD_TRIGGERS_START`,
`DRUM_PADS`; `readings::MAX` = 16) for the editor's pad flashes.
Voice readings (T28, `instruments::voice_readings`; `readings::MAX` = 64): `poly_synth`,
`electric_piano`, `sampler`, `drum_sampler` publish the held-key mask (`HELD_NOTES_START`, 8
integer-valued 16-bit words; note-on to note-off, whatever the source: playback, live MIDI,
previews) and the newest `MAX_VOICES` (4) voices (`VOICE_COUNT`, `VOICES_START` x `VOICE_FIELDS`:
note, zone, playhead seconds of the file, released, ms since note-on / release, amp level);
`HeldNotes::decode` / `decode_voices` read them. A stopped graph that renders nothing marks the
probe inactive (no stale readings). App: `AppState::live_voices(device)` (`state::live_voices`)
/ `lit_keys(r, &live)` (previews + held keys) light the synth keyboards, the sampler map/keys
strip (zones by the voices playing them) and drum pads (`live_glow`); playheads on the selected
zone / pad waveform (`ui::devices::playheads`, faint on sounding pad thumbnails); ADSR voice
dots (poly synth, sampler) and EP note-picture dots (`voice_time`) from the voices.
`drum_machine` readings: one trigger counter per voice (`readings::DRUM_VOICE_TRIGGERS_START`,
`DRUM_VOICES` = 7 in `DRUM_VOICE_NAMES` order kick..perc), +1 per note-on (percussion notes count as perc).
Instruments receive silence in `left/right` and must write (not add) their output.
Events are sorted by `offset` within the block.
