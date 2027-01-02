# cadenza-model — contract

Moved from CLAUDE.md (kept in sync with the code: update it when the contract changes).
Core types, `Command` and `Document` are in CLAUDE.md; this file holds the rest.

## Track arpeggiator

`Track::arpeggiator` is an `Option<Box<Arpeggiator>>`. Only instrument tracks
can hold a pattern. Missing settings skip processing and serialize as an omitted field.
Project format version 1 stays unchanged. `TrackSummary` includes the full pattern
when present. `Command::SetArpeggiator { track, settings }` replaces the settings
in one undo step. `None` clears them. Setting `enabled` to false keeps the pattern
for later. Only enabled settings enter `freeze_source`.

The model validates settings on edit and project load. `Arpeggiator` and `ArpStep`
reject unknown fields. Omitted fields use these defaults.

| Field | Default | Accepted values |
| --- | --- | --- |
| `enabled` | `true` | Boolean |
| `mode` | `up` | `up`, `down`, `up_down`, `as_played`, `random` |
| `rate` | 4 | 1, 2, 3, 4, 6 or 8 steps per quarter note (1/4, 1/8, 1/8T, 1/16, 1/16T, 1/32) |
| `octaves` | 1 | 1–4 including the played octave |
| `swing` | 0 | 0–75% of a straight step, delaying the second step of each pair |
| `steps` | Eight default steps | 1–16 `ArpStep` objects |
| `steps[].velocity` | 100 | 0–150% of the input velocity. Zero is a rest. |
| `steps[].gate` | 70 | 1–100% of the step's duration after swing |
| `steps[].transpose` | 0 | −24 to +24 semitones |

`Arpeggiator::position(beat)` returns the absolute step index and fractional
progress within the swung step. The [player](cadenza-engine.md#track-arpeggiator)
and editor share this calculation. The rhythm and pitch cycles repeat independently.
Rests advance both cycles. The original notes and controller lanes stay in the clip.

## Track velocity variation

`Track::velocity_variation` is an integer percentage (`u8`, 0–100) for
[playback](cadenza-engine.md#track-velocity-variation). `Command::UpdateTrack`
accepts this field only for instrument tracks. Omitting it from `TrackPatch`
keeps the previous value. Zero disables variation and is the default for older projects.
The project, `TrackSummary` and `freeze_source` omit zero, preserving existing
files and freeze fingerprints. A nonzero setting participates in freeze checks.

## Drawn LFO

An LFO in `Device::modulators` accepts the existing shape strings `sine`, `triangle`,
`saw`, `square` and `random`. `LfoShape::ALL` lists these five choices. A custom
cycle uses `LfoShape::Drawn([i8; LFO_POINTS])`. Its JSON `shape` is an object
with exactly 17 integer levels from −100 to 100. For example, this cycle rises
from −1 to +1 and returns to −1.

```json
{"shape":{"drawn":[-100,-75,-50,-25,0,25,50,75,100,75,50,25,0,-25,-50,-75,-100]}}
```

The array length is fixed on deserialization. `validate_modulators` also checks
each level on commands and project load. The first and last levels are independent.
A cycle spans 16 equal linear segments. `sync_beats` (0.0625–64 quarter notes)
overrides `rate_hz` (0.01–40 Hz). `phase` (0–1) and `retrigger` (`free`, `note`,
`transport`) apply to drawn and named shapes alike. `SetModulators` replaces the
device's list, up to eight sources with at most 16 targets each. Each target has
a unique parameter ID within its source and a signed depth of −1 to +1.

## Custom wavetable

For [Poly Synth](cadenza-dsp.md#poly-synth), `Device::state` carries the imported
wavetable as base64 in the `.cdz`. The project can reopen without the source WAV.
Each device has one slot. `osc1_table` and `osc2_table` can select it independently
with ID 16. The slot belongs to the device even when neither oscillator selects it.
User presets include this state alongside the parameters and modulators.
The [WAV importer](cadenza-engine.md#electronic-production-tools) updates the
slot and oscillator selection together with `Command::SetDeviceState`.
Before base64 encoding, the payload starts with four ASCII bytes `WT01`,
followed by 1–32 mono cycles of 2048 signed little-endian 16-bit samples each.

## MIDI Humanize

`model::humanize` shares one planner across the piano roll, the `humanize` CLI,
`daw_humanize` and profile-based `humanize_notes`. Resolve `Settings::preset`
before overrides. `plan` validates the settings and returns seeded note patches
and statistics for one project snapshot. An empty ID set selects all notes
starting inside the clip. Explicit IDs must all be visible, so callers must
handle an empty filter result separately. Amount zero gives an empty plan.
`Plan::command` returns one `UpdateNotes` for changes to start, velocity,
length or expression. It returns `None` for an empty plan.

`Profile::ALL` exposes `natural`, `boom_bap`, `tight`, `bass`, `keys`, `guitar`,
`strings`, `melody`, `strumming`, `winds`, `bowing`, `pocket_drums`, `pocket_keys`,
`pocket_bass`, `pocket_melody`, `club_drums`, `sub_bass`, `pulse`, `pads`, `lead`
and `percussion`. Only the three drum profiles use GM drum pitches and `snare_ms`.
With `protect_downbeat` enabled, Boom bap and Pocket Drums preserve the timing
of GM kicks 35/36 on bar lines. Club Drums protects every kick and Sub Bass locks
on-beat starts. Pulse alternates plucked attacks, Pads balances chord voices,
Lead follows phrase breaks and Percussion alternates pitched mallet strokes.

Phrase context includes unselected notes. Strumming alternates direction and
accents the leading string. Negative `strum_ms` reverses the first stroke.
Bowing distinguishes slurs between different pitches from repeated strokes,
even within a chord. Both restart after a beat of silence. Winds shapes a swell
and shortens the final note for breath, accounting for existing rests. Phrases
end at a half-beat rest, a meter change or the end of the second bar, whichever
comes first.

The four Pocket profiles share a four-bar pulse based on song position, meter
and seed, independent of note IDs. Pocket Bass also considers nearby kick hits
on eligible drum tracks. See [ensemble performance](../design/ensemble-performance.md).

Timing uses the song tempo and meter at the chosen clip instance. Swing delays
only straight odd sixteenths. Edits preserve onset order, visibility in linked
copies, silent velocities and the timing of existing same-pitch overlaps. Notes
with bend, pressure or timbre curves retain their length. Editable tails can
shorten to avoid the next attack of the same pitch.

Four `Settings` fields accept `f64` values from 0 to 1. Missing fields deserialize
as zero. The original 15 presets keep all four at zero. The six new presets
set `anchor` and `preserve`, and some set `phrase`. Every preset leaves expression
off. Timing protection reduces new shifts without snapping notes to the grid.

| Field | Effect |
| --- | --- |
| `anchor` | Reduces the added timing shift on beats, including dotted beats in compound meter. |
| `preserve` | Reduces the shift of notes already off the grid. Straight 32nds and sixteenth-note triplets count as grid positions. |
| `phrase` | Shapes velocity across a rise and fall. A half-beat rest, meter change or two bars starts a new phrase. |
| `expression` | Adds a gentle per-note pressure, timbre and pitch bend swell. `Stats::expression_changed` counts notes receiving curves. |

`can_add_expression` accepts Natural, Strings, Pads, Melody, Pocket Melody, Winds,
Bowing and Lead. An active arpeggiator, a built-in kit or an active Rack drum
layer on any linked destination blocks expression. The planner skips silent
notes, same-pitch overlaps (including other clips on the same track) and notes
with any existing bend, pressure or timbre curve. The gesture fits the shortest
audible gate across linked copies after timing and length edits. Its duration
must reach 300 ms at every destination and allow distinct ticks for all points.
The seed, original song tick and pitch shape the swell. Each curve spans 16–32 intervals (target 24 ms), starting
at rest on tick zero and returning to rest one tick before the gate ends.

## Automation, clips and project files

Automation segment shapes (FL-style curves): each point's `shape` + `tension` shape the segment
to the next point through ONE function, `PointShape::interpolate(tension, from, to, t)`
(`progress` = 0..1 fraction), used by `automation_value`, the engine's per-sample `Curve` and the
app's drawing. Linear + tension = single exponential curve (`(1 - e^(-8τt)) / (1 - e^(-8τ))`,
τ = 0 is exactly `t`, `bend(-τ, t) = 1 - bend(τ, 1 - t)`; + = fast start); double_curve = two
mirrored halves, point-symmetric about the middle (+ = ease in/out); stairs = `stairs_steps(τ)`
equal steps (2 at -1, 9 at 0, 16 at 1, `MIN_STAIRS`/`MAX_STAIRS`); hold/smooth ignore tension.
`SetAutomation` refuses tension outside -1..=1 (or NaN).

Audio clips store optional `gain_regions` in seconds from the start of the source file.
`SetClipGainRegions` replaces the ordered list in one undoable command. Intervals must
be finite, positive in length and disjoint. Ramps stay inside each interval and use at
most half its duration. Trimming a clip can hide regions without erasing them.

Sample zones (`model::sample`) store the sample-based instruments' mappings in
`Device::zones`. JSON format version 1 requires `sample`, `key_low`, `key_high`
and `root_key`. Paths are absolute like audio clips. `SampleRef.name` keeps the original
file name so "collect project files" can relocate or rename them. Validation
requires keys 0–127, low ≤ high, velocity 0–1, tune ±48, gain −60 to +24,
end > start, loop_end > loop_start, crossfade 0–10 s, choke groups ≤ 16,
round-robin groups ≤ 128 and at most 1024 zones. `root_from_file_name`
("Piano C3", "pad_F#2", "Strings_60"; 60 = C4), `zone_summaries` (get_project lists zones).

Clip fades are in **seconds**, not beats: like `offset_seconds` they shape the recording
(de-click, natural decay) and must not stretch with tempo changes; AI tools accept beats too
and convert at the clip edge. AddClip/SetClipFades reject a fade (or fade_in + fade_out)
longer than the clip at the current tempo; later resizes/tempo changes are not rejected —
the engine scales fades down proportionally to fit.

Time signatures (phase 17): changes are stored by **bar index**, not tick, so a change always
starts a bar and editing an earlier signature only moves later bar lines (content stays at its
ticks, like tempo changes). `cadenza_core::Meter<'_>` (`Project::meter()`, allocation free:
`bar_at/bar_start/bar_floor/bar_ceil/bar_position/tick_at_bar_position/bbt/tick_at_bbt/
bar_lines/segments_between/change_ticks/signature_at`) is the single bar/beat math (beats are
the denominator note); `MeterMap` owns a copy. Summary: `time_signature` (bar 1) +
`time_signature_changes [{bar (1-based), beat, time_signature}]`, marker bars and
`length_bars` follow the changes. At most 1024 changes, bar index 1..=100000.

Controller lanes (phase 17, `model::controller`): MIDI semantics, each point is one event whose
value holds until the next (FL event editor). `Controller` serializes as a string and parses
names ("sustain", "mod wheel", "bend", "aftertouch", "CC 74"); `default_value` (bend center,
CC7 100, CC10 center, CC11 full, else 0) is the resting value; `is_switch` (CC64..69). Pure
helpers: `window` (split/trim: the value in effect at the cut becomes a point at 0), `ramp`
(MIDI-quantized, curved), `splice`. `takes::split_clip` carries lanes; validation: ticks >= 0,
values in range, one lane per controller, <= 100000 points (points past the clip end are kept
but never played). Summary: `controllers: ["cc1 (12 events, 0.00..1.00)"]`.

Folders (phase 17): `TrackKind::Folder` tracks hold other tracks (`Track::folder`, nesting
allowed, no cycles); they carry no audio (no clips/devices/sends: rejected with actionable
errors). Their volume is a dB offset for every track inside (VCA), their mute/solo apply to
them. `Project::folders_of` (innermost first) / `folder_contents` (any depth, display order).
Removing a folder moves its tracks up to its parent (undo restores). Summary: `folder`.

Linked clips (T39, `model::links`): clips sharing `Clip::link` hold identical MIDI content
(validated on AddClip / `UpdateClip { link }` (double option, `null` = unique) and on load);
AddNotes/RemoveNotes/UpdateNotes/SetControllerLane on one copy are applied to every copy in
the same step (`apply::sync_link`), so undo restores all. Lengths may differ: shared notes
must start inside the longest copy (`validate::content_span`), shorter copies just stop
earlier (engine/export skip notes past a clip's end; load validation does not bound linked
notes). Builders: `copy_clip` (linked copy; an unlinked source joins `new_link`),
`make_unique` / `unique_commands` (also frees the last remaining copy; a copy holding shared
notes past its end is replaced by a trimmed one with the same id), `link_count`;
`takes::split_clip` unlinks first. Summary: `link: [other clip ids]`; MCP `duplicate_clip
{ linked }` (default false), notes/controller tool descriptions mention linked copies.
Implemented extras: `ResetParam` (inverse of a first `SetParam`), `UpdateSend`, optional `index`
on AddTrack/InsertDevice/AddSend, `UpdateClip` can move a clip to another track. Instruments are
removed with `SetInstrument { device: null }`. Removing a track drops its lanes and sends that
target it and re-routes its dependants to Master (undo restores all). MIDI clips only on
Instrument tracks, audio clips only on Audio tracks. Device param ranges are NOT validated
here (model doesn't know devices) — callers with registry access (mcp) must validate.

Takes (phase 16, `model::takes`): clips sharing a `Take::group` are alternative takes of one
stretch of a track (loop recording passes, a recording over existing clips); only the active
take plays (`Clip::plays()`; the engine skips the others, `edits::overlaps`/rubber bands ignore
them). `UpdateClip { take }` (double option) changes membership; pure builders return ordinary
commands: `select_take(clip)` (Batch "Select take"), `split_clip(.., right_id, right_take)` (shared
with the app's S split), `split_group(group, at, new_group)` (split comping: each part keeps every
take), `comp_range(clip, from, to)` (swipe: splits at both ends + selects, Batch "Comp take", built
on a scratch `Document`), `flatten_group` (keep what plays). `Track::input` is edited with
`UpdateTrack { input }` (Audio tracks only, channels 0..=63). Both fields are optional in JSON
(format_version stays 1); summaries show `input` and `take`.

Project files (phase 14, `model::files`): a portable project is a folder
`<Name>/<Name>.cdz` + `Audio/` (recordings, imports, processed copies) + `Samples/`
(collected zone files) + `Renders/` (exports) + `.cadenza/` (autosaves, session marker; safe to
delete). Project files are `.cdz` (JSON text) and nothing else: `load_json`/`save_json`/
`save_json_absolute` refuse other names (`ModelError::NotAProjectFile`, `files::is_project_file`,
`PROJECT_EXTENSION`); archives are `.cdzpack` (`ARCHIVE_EXTENSION`), archives from before 0.2
(`.cadenzapack`/`.cadenza.zip`/`.zip`) still unpack, their `<Name>.cadenza.json`
(`LEGACY_PROJECT_SUFFIX`) extracted as `<Name>.cdz`. In memory every file path is absolute; `save_json(path)` stores paths inside the folder
holding the file relative to it (`/` separators) and `load_json` resolves them against that
folder, so moving the folder keeps working; other paths stay absolute and old absolute
projects load unchanged (format_version stays 1). `save_json` is atomic (temp + fsync +
rename, dir fsync) and keeps the previous file as `<file>.bak` (`backup_path`,
`write_atomic`); `save_json_absolute` (autosaves) writes absolute paths without a backup.
`file_refs()` lists audio clip files and sample zones (`FileRef { path, name, used_by }`),
`missing_files()` the absent ones, `relink_commands(fn)` builds the `UpdateAudioClip` /
`SetSampleZones` commands that repoint references (zones keep their original names);
`ProjectLayout` names the folders, `sanitize_file_name`, `project_stem`.
