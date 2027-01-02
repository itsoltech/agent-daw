# cadenza-dsp — contract

Moved from CLAUDE.md (kept in sync with the code: update it when the contract changes).

```rust
pub enum DeviceRole { Instrument, Effect }
pub struct ParamInfo { id: &'static str, name: &'static str, min: f32, max: f32, default: f32,
	unit: &'static str, description: &'static str }
pub struct DeviceInfo { id: &'static str, name: &'static str, role: DeviceRole,
	description: &'static str /* written for an AI choosing devices */, params: &'static [ParamInfo] }
pub enum MidiEvent { NoteOn { offset: u32, pitch: u8, velocity: f32 }, NoteOff { offset: u32, pitch: u8 }, AllNotesOff { offset: u32 },
	ControlChange { offset, controller: u8, value: f32 /* 0..1 */ }, PitchBend { offset, value: f32 /* -1..1 */ }, ChannelPressure { offset, value: f32 } }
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
	fn save_state/load_state, presets() -> Vec<PresetInfo>, load_preset(key)  // non-realtime, plugins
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

Poly Synth library (`presets/poly_synth.rs`, design `docs/design/synth-preset-library.md`): 93
genre presets in `SYNTH_CATEGORIES` (Bass, 808, Lead, Pluck, Keys, Bell, Pad, Choir, Strings, Brass,
Arp, FX), 31 with modulators; no artist/song/brand names in shipped text. A built-in preset is the
whole patch: loading replaces params and modulators (`engine::factory::{preset_modulators,
apply_preset}`). `engine/tests/preset_library.rs` plays each with a category phrase: -15..-10 LUFS
momentary (`LoudnessMeter::momentary_max`) unless peak-limited (>= -2.5 dBTP), <= -1 dBTP, every
modulator audible; `CADENZA_PRESET_AUDITION_DIR=dir ... --ignored audition_presets` writes WAVs.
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
velocity layers; stolen/choked voices fade 4-5 ms in spare slots), `util::interp` (cubic
Hermite up to 1.25x, table windowed-sinc with cutoff 1/ratio above), `util::pitch` (YIN
`detect_pitch`). `uses_samples(id)`; factory presets carry `FactoryZone`s naming files of the
factory sample folder (`factory_samples::*`); `FactoryZone` builders `vel(low, high)`, `rr(group)`,
`tune`, `attack`, `reversed`.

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
`gain` (11), `pitch_correct` (10), `limiter` (8), `guitar_amp` (7) and `wah` (6).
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

Wavetables (T35, `util::wavetable`): poly_synth `oscN_wave` 4 = Wavetable (appended choice; defaults
bit-identical; `wavetable_params_leave_the_classic_waves_bit_identical` checks table/position never touch the other waves) with `oscN_table`
(Basic sine→tri→saw→square, PWM, Formant vowels, Harmonics sweep, Digital sync/crush) and
`oscN_position` 0..1 (smoothed; automatable/modulatable). 5 tables × 32 frames, generated once per
process (`tables()`, own radix-2 FFT, `PolySynth::new`) as 10 mipmaps by harmonic truncation (512..1
harmonics, `Table::level_for(inc)` keeps them under Nyquist, chosen at control rate); linear between
samples and frames. `response::wavetable_frame` draws a frame from the same tables. Presets "Vowel
Pad", "Digital Pluck"; MCP `get_device_info` lists `wavetables` for poly_synth.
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
