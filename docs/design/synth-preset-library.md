# Poly Synth preset library

Agent DAW 0.8.0 ships **250 Poly Synth sounds in 12 categories**. The first 93 entries in
[`poly_synth.rs`](../../crates/dsp/src/presets/poly_synth.rs) retain their order. The 157
new patches in [`electronic.rs`](../../crates/dsp/src/presets/electronic.rs) follow them.
[`presets.rs`](../../crates/dsp/src/presets.rs) assembles both arrays into one static
slice for `factory_presets("poly_synth")`. The browser groups sounds by category across
the two banks. The [electronic music guide](../electronic.md) walks through a complete
arrangement with the editor and CLI.

## Method

The original bank drew on two passes over published sound-design breakdowns. One covered
genre staples in trap, drill, phonk, amapiano, Afro house, reggaeton, pop, synthwave,
EDM, house, techno, bass music, lo-fi and ambient. The other covered individual sounds
with public breakdowns. The study recorded about 155 recipes, distinguishing sourced
values from estimates. The [sources](#sources) below refer to that study.

For the original bank, a percentage on a logarithmic cutoff dial translated to a frequency
between 20 Hz and 20 kHz. A pulse-width setting became a position in the PWM table.
Several original patches used a short filter transient to suggest a pitch drop. Retaining
these recipes keeps the original attacks available for comparison.

The electronic bank starts with the musical role of each patch. For instance, **808 Door
Slam** uses a steep pitch drop over a long decaying sine, **808 Viaduct** prioritizes
overlapping slides, and **808 Wire Tap** leaves room for closely spaced hits. **Horizon Pad**
spreads four copies per note across a sustained chord. **Skyline Supersaw** reserves
the full 16-copy stack for a single melodic line. Of the 157 additions, 132 use one to
three copies per note. The presets and their descriptions use generic names and give
playing suggestions without artist, song or product references.

## Patch controls

The [synth](../../crates/dsp/src/instruments/poly_synth.rs) has 16 notes of polyphony.
Each note runs a pair of oscillators through the same filter and amplitude envelopes.

| Control | Behaviour | Example |
|---|---|---|
| `unison`, `unison_detune`, `unison_width` | 1–16 pairs per note, spread in cents, stereo width 0–100%. Reducing width preserves the mono sum. | Eight Lane Lead |
| `phase_spread` | 0% retains the original phase offsets. Above zero, the starting phases vary per attack in a repeatable sequence. | Jelly Chord |
| `mono`, `legato`, `glide` | Mono uses last-note priority. Overlapping notes glide, and legato keeps the envelopes running. Polyphonic glide retains the previous-note behaviour. | Anchor Sub |
| `pitch_env`, `pitch_decay` | Both oscillators start up to 48 semitones above or below the key. The pitch offset decays to 0.1% over 1–5000 ms. | Tunnel Impact, Runway Riser |
| `drift` | Slow independent tuning variation per voice. 0% by default, up to ±10 cents at 100%. | Try 10% on Horizon Pad. |
| `filter_mode`, `filter_slope` | Low-pass (0), high-pass (1), band-pass (2), Formant (3) or Comb (4). One or two stages give 12 or 24 dB/octave for LP and HP, 6 or 12 per side for BP. | Cork Acid, High Wire Lead, Paper Reed |
| `velocity_sensitivity` | Velocity scales both note level and filter envelope amount. With positive modulation, louder accents open the filter further. | Knuckle Bass |

For either oscillator, select wave 4, set the table number and move position from 0 to 1.
The [wavetable bank](../../crates/dsp/src/util/wavetable.rs) keeps the first five IDs
stable. In order, the tables are Basic, PWM, Formant, Harmonics, Digital, Sub Drive, Reese,
Growl, Acid, Wavefold, FM Bell, Pluck, Glass, Brass, Air and Comb Saw. All 16 appear in the
electronic bank. Older projects default to full stereo width, fixed phase offsets,
low-pass filtering, zero pitch offset and polyphonic playback.

### Custom wavetable

The two oscillators share a single **Custom** table (ID 16) per device. Each oscillator
has its own position. Importing another table replaces that slot for both oscillators.
In the wavetable picker choose **Import WAV…**. The CLI equivalent on a Poly Synth track
is `agent-daw midi wavetable @t1 file.wav --osc 1` (oscillator 1 or 2).

The [importer](../../crates/engine/src/wavetable.rs) accepts mono or stereo WAV with
16-, 24- or 32-bit integer PCM or 32-bit float samples. Input can be one power-of-two
cycle of 64–2048 frames or a sequence of 1–256 cycles of 2048 frames each. The engine
averages stereo channels and retains up to 32 representative cycles including the
first and last. It normalizes the selected cycles individually and stores each as
2048 mono 16-bit samples. Projects embed the table as base64 in `device.state`.
User presets also capture this state, so playback after loading either format is
independent of the source WAV.

## Format and behaviour

- `FactoryPreset` stores the name, category, description, parameter map, sample zones and
  modulators. Use `cadenza_dsp::SYNTH_CATEGORIES` for these 12 sound roles.
  `PRESET_CATEGORIES` also includes categories for other devices.
- [`preset_modulators` and `apply_preset`](../../crates/engine/src/factory.rs) turn a
  factory recipe into a device configuration. Loading a built-in patch replaces the
  explicit parameters and modulators. Unspecified parameters revert to their defaults.
  User presets retain modulator settings too.
- **113 patches carry modulators**, including 82 in the electronic bank. Across the two
  banks, 78 patches use at least one tempo-synced LFO. **Triplet Maw** restarts a
  triangle at note-on. **Welded Reese** runs two transport-synced cycles at different
  rates. **Plectrum Lead** follows the instrument's own level.
- A [modulation target](../../crates/engine/src/modulation.rs) uses a depth from −1 to 1
  times the parameter's full range. A cutoff depth of 0.01 therefore moves the base by
  up to 199.8 Hz. User-drawn LFOs store 17 signed integer levels from −100 to 100 and
  interpolate linearly. The first and last points are independent.
- **Arp** as a preset category describes articulation. The
  [track arpeggiator](../../crates/model/src/arpeggiator.rs) generates the actual notes
  before the instrument. A [Volume Shaper](../../crates/dsp/src/effects/volume_shaper.rs)
  insert processes audio after the instrument. Its 17 points specify gains from 0 to
  100%, with beat or external sidechain triggering. Both settings survive a change of
  instrument preset.
- The CLI lists names with `agent-daw inspect builtin:poly_synth --presets`.
  `list_presets` accepts `category` and `query` for an installed device. An unfiltered
  list of more than 30 matches omits descriptions. `load_preset` takes the name and an
  optional `source` of `factory` or `user`. `get_device_info` groups names by category.

## Library

| Category | Total | Original bank (93) | Electronic bank (157) |
|---|---:|---|---|
| Bass | 40 | Sub Bass, Reese Bass, Garage Reese, Rubber Tech Bass, Rolling Sub, Organ House Bass, Disco Octave Bass, Acid Line, Wobble Bass, Vowel Wobble, Eighties Pulse Bass, Outrun Sweep Bass, Log Drum, Pump Bass | Anchor Sub, Springboard Sub, Half Light Bass, Concrete Dub Sub, Tidal Sub, Bubble Roller, Warehouse Donk, Knuckle Bass, Shuffle Drawbars, Piston Bass, Cork Acid, Reverse Jack, Bronze Octaves, Dune Log Bass, Breakbeat Fifth, Freight Reese, Welded Reese, Triplet Maw, Bassline Reply, Backspin Bass, Cavern Call, Clank Step, Elastic Notch, Ragged Jump, Sinking Floor, Interlock Bass |
| 808 | 16 | 808 Clean, 808 Glide, Drill Slide 808, Punch 808, Rage 808, Phonk 808 | 808 Door Slam, 808 Paper Cone, 808 Viaduct, 808 Redline, 808 Pendulum, 808 Updraft, 808 Wire Tap, 808 Low Rider, 808 Siren Tail, 808 Long Throw |
| Lead | 38 | Night Drive Lead, Euphoria Lead, Fjord Hook Lead, Trance Supersaw, Festival Lead, G-Funk Whistle, Trap Sine Lead, Smoke Flute, Bendy Square Lead, Darkwave Sync Lead, Rave Scream Lead, Hyperpop Supersaw, Honky Resonant Lead, Gated Techno Lead, Mono Synth Lead | Skyline Supersaw, Eight Lane Lead, Flashbulb Lead, High Wire Lead, Turbine Hook, Whitecap Lead, Heartbeat Saw, Honey Slide, Switchback Square, Jetty Flute, Paper Reed, Cut Vowel, Satin Whistle, Reed Duet, Blue Neon, Ignition Sync, Citric Run, Tripwire Lead, Rotor Siren, Tin Arcade, Meteor Lead, Plectrum Lead, Prism Ladder |
| Pluck | 24 | Pluck Lead, Digital Pluck, Melodic Techno Pluck, Dark Trap Pluck, Tropical Pluck, Progressive Pluck, Afro Marimba, Rubber Bloop, Dream Pluck | Mandarin Pick, Porcelain Drop, Palm Mute, Pogo Pluck, Saltwood, Frost Line Pluck, Quill Pluck, Neon Raindrops, Crosscut Pluck, Tow Rope, Gourd Pluck, Vine Pluck, Short Circuit Pluck, Flare Pluck, Amber Harp |
| Keys | 26 | House Chord Stab, Progressive Stab, Rage Chord Stab, Lofi Tape Keys, Glass Keys, Velvet Keys, Tine Keys, Tremolo Keys, House Organ, Pop Square Keys, Midnight Keys | Boiler Chord, Dub Chord Throw, Skate Organ Stab, Piano House Chord, Latchkey Stab, Jelly Chord, Bite Size Stab, Night Bus Keys, Revolution Organ, Velour Lounge, Wire Piano, Reverse Keys, Hollow Steps, Radio Keys, Ice Rink Keys |
| Bell | 11 | Haunted Bell, Glass Bell, Steel Drum Bell, Music Box, 808 Cowbell | Harbour Bell, Steel Petal, Alloy Clave, Cathedral Glass, Neon Gong, Bottle Bank |
| Pad | 25 | Warm Pad, Vowel Pad, Eighties Dip Pad, Future Bass Chords, Wobble Chords, Dusty Lofi Pad, Ambient Bloom, Sunrise Pad, Lush Jazz Pad, Psych Filter Pad, Liquid Pad | Horizon Pad, Midwater Pad, Air Gap Pad, Carbon Pad, Floodgate Pad, Dusk Tape, Heat Mirage, Velvet Current, Side Street Pad, Afterimage Pad, Slow Orbit, Breakwater Pad, Palm Shadows, Permafrost |
| Choir | 7 | Dark Choir, Disco Choir, Snow Choir | Open Gallery, Choral Steps, Crypt Voices, Cloud Choir |
| Strings | 10 | Outrun Strings, String Machine, Indie Strings | Arc Lights, Disco String Stab, Smoke Cellos, Polar Tremolo, Nylon Ensemble, Ribbon Strings, Threadbare Strings |
| Brass | 10 | Arena Brass, Replicant Brass, Swell Brass, Fanfare Brass, Psych Brass | Block Party Brass, Fog Signal, Tin Roof Stab, Night Train Horns, Alarm Brass |
| Arp | 22 | Eighties Horror Arp, Night Pulse Arp, Disco Sequence, Progressive Arp, New Wave Sequencer, Rising Filter Arp | Orbit Arp, Stairwell Arp, Bamboo Run, Arcade Relay, Prism Rain, Razor Grid, Silk Thread Arp, Tunnel Runner, Psy Spiral, Reed Skipper, Lantern Arp, Cable Arp, White Lines Arp, Broken Clock, Waterwheel, Chase Lights |
| FX | 21 | Dark Drone, Noise Riser, Laser Zap, Random Burble, Downlifter | Runway Riser, Steam Vent, Spiral Riser, Vacuum Pull, Lighthouse Sweep, Snare Ladder, Halo Lift, Tilt Down, Tunnel Impact, Whiteout Fall, Ricochet, Radio Beacon, Transformer Hum, Airlock Release, Tape Brake, Comet Dust |

## Listening and level checks

[The library test](../../crates/engine/tests/preset_library.rs) renders a category-specific
phrase at 48 kHz. Bass lines include octave jumps, the 808 phrase has overlapping slides,
arps play sixteenths, and pad chords last four beats. Names containing “stab” or “chord”
select the offbeat stab phrase before category matching. FX play a held fifth. Leave
two beats for the tail when reproducing these measurements.

```sh
cargo test -p cadenza-engine --release --test preset_library
CADENZA_PRESET_AUDITION_DIR=dir cargo test -p cadenza-engine --release --test preset_library -- --ignored --nocapture
```

The audition pass writes one WAV per preset and prints momentary and integrated
loudness, true peak, crest factor and five band energies. When adding a sound, choose
a unique name and a 60–400 byte description of the timbre and playing technique. Set
a single `gain` in dB and check both the rendered phrase and these limits.

- The loudest 400 ms must fall between −15 and −10 LUFS momentary, inclusive. A quieter
  patch may pass when its true peak reaches at least −2.5 dBTP. This leaves room for
  short attacks and deep subs.
- The maximum allowed true peak is −1 dBTP.
- With all modulators disabled, the RMS difference from the modulated phrase must be
  at least −26 dB relative to the dry left channel. This checks the combined effect of
  the assignments on each patch.
- The device must pass model validation and each modulator target must exist on the synth.

## Remaining design limits

- Cutoff modulation is linear in Hz, so depth needs retuning at different base frequencies.
- The FM Bell table sweeps through precomputed sidebands. Independent FM ratios, an
  index envelope and a third oscillator would support more complex tones.
- Oscillator 2 spans ±24 semitones. Use +19 for an upper fifth when +31 is out of range.
- The built-in ADSRs control amplitude and filter cutoff. Other parameters can follow
  a drawn cycle or the device level. A separately routable ADSR, delayed LFO start and
  LFO fade-in remain useful for expressive leads.

## Sources

The study reviewed about 60 Syntorial recipes with complete values from
<https://www.syntorial.com/preset-recipe-sitemap1.xml> and
<https://www.syntorial.com/preset-recipe-sitemap2.xml>.
Reverb Machine documented the following patches with instrument settings.
<https://reverbmachine.com/blog/how-kavinsky-created-nightcall/>,
<https://reverbmachine.com/blog/drive-synth-sounds-2020/>,
<https://reverbmachine.com/blog/tame-impala-synth-sounds/>,
<https://reverbmachine.com/blog/vangelis-blade-runner-synth-sounds>,
<https://reverbmachine.com/blog/mgmt-kids-synth-sounds/>,
<https://reverbmachine.com/blog/exploring-the-yamaha-dx7-pt2/>.
The study also used these Attack Magazine Synth Secrets articles.
<https://www.attackmagazine.com/technique/synth-secrets/808-bass-with-saturation/>,
<https://www.attackmagazine.com/technique/tutorials/reese-bass-redux/>,
<https://www.attackmagazine.com/technique/synth-secrets/fred-again-inspired-reese-basslines-with-twin-3/>,
<https://www.attackmagazine.com/technique/synth-secrets/detuned-festival-leads-with-ableton-drift/>.
Additional genre guides informed the original bank. <https://www.edmprod.com/how-to-make-phonk/>,
<https://musictech.com/tutorials/fl-studio/making-melodic-techno-plucks-in-fl-studio>,
<https://articles.roland.com/?p=67237> (amapiano), <https://www.kvraudio.com/forum/viewtopic.php?p=7983521>
(log drum), <https://musicradar.com/how-to/how-to-create-an-80s-juno-style-pad-sound>,
<https://www.musicradar.com/tuition/tech/how-to-create-a-korg-m1-style-organ-bass-sound-642650>,
<https://www.soundonsound.com/techniques/synthesizing-cowbells-claves>,
<https://violetrecording.com/how-to-make-808-slides/>, <https://noisechest.com/articles>.
