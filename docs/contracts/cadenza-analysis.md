# cadenza-analysis — contract

Moved from CLAUDE.md (kept in sync with the code: update it when the contract changes).
Scope: (phase 18b)

Pure, offline (allocates; never on the audio thread). The level meters moved here from the
engine (`levels`, `loudness`, `bands`, `Analyzer -> LevelStats`; the engine re-exports them).
`spectrum::SpectrumAnalyzer` (realfft, 8192-point Hann, 50 % hop): mean third-octave mid/side
levels (`THIRD_OCTAVE_HZ`, 31 bands; band power = mean square, so a sine reads its RMS),
`Stereo { width (side share), low_correlation, low_side_db }` below 120 Hz, and a `Timeline`
of octave levels (`OCTAVE_HZ`, 10 bands) per hop. `detail::DetailAnalyzer -> Detail` = both.
`roles::Role` (kick, drums, perc, bass, keys, guitar, pad, lead, vocal, strings, brass, fx,
other; `infer_role(name, instrument, library hints)`, `balance_db`, `high_pass_hz`,
`ownership(octave)`). `masking::masking` ranks pairs colliding in the same octave band at
the same time (both within 10 dB of the band total and 6 dB of each other; best band per
pair; `cut` = lower owner, else less energy share). `targets::MixTargets { lufs,
true_peak_db, profile: ToneProfile (pop/electronic/hiphop/rock/acoustic/orchestral curves),
roles, notes, source }` (`from_style`, default -14 LUFS / -1 dBTP / pop).
`issues::find_issues(master, tracks, targets, masking, warnings) -> Vec<Issue { id "i1",
severity, kind, track_id, message, moves }>` (clipping/true peak, loudness via limiter drive or
fader, phase, narrow image, wide low end, tone balance vs curve, over-compression, hot
channels, role balance vs median anchor, rumble -> high-pass, masking -> bell cut).
`moves::MixMove` (tagged `move`: gain, pan, eq {kind bell|low_shelf|high_shelf|high_pass|
low_pass}, compressor, limiter, send {bus_id | effect: reverb|delay}) is the fix vocabulary;
a send by `effect` targets the song's return (bus carrying that built-in, `return_bus`) and
creates "Reverb"/"Delay" (100 % wet) in the same batch when missing, only raising an existing
send (the narrow-image issue proposes two reverb sends). `reference::compare(mix, ref)`:
loudness/crest/width deltas, octave shape deltas after level matching, findings, master EQ
moves. `masking::collisions_for(target, inputs)` / `issues::track_collisions(tracks, id)` (T32): every other
track colliding with one track, per octave band (EQ collision view). `match_eq` (T31): `match_target(reference, source)` (third-octave reference - source, 5-tap
smoothed, level matched over 63 Hz-12.5 kHz, near-silent bands 0) and `fit(target, &MatchOptions { amount 0..1,
max_gain_db (6), max_bands (5) }) -> MatchFit { bands: [MatchBand { kind, freq_hz, gain_db, q }], target_db,
fitted_db, before_db, residual_db }`: greedy (LS, 3 bells, HS on sixth-octave grids, least-squares gains) then 3
refinement passes; RBJ shapes at 48 kHz (`band_response_db`). moves. Engine: `analyze_mix_detailed(project, opts, progress) -> DetailedMix { report,
master: Detail, tracks: Vec<TrackDetail> }` taps every channel like the stem export
(cancellable).

For [signal measurements](../production-tools.md#measure-the-project), `AlignmentAnalyzer`
estimates signed lag and polarity, abstaining on ambiguous material. `ToneAnalyzer` resolves
products of one or two known frequencies. `PeakLocator` reports sample positions and separate
intersample estimates. The engine provides time-aligned track readings for each peak.

## Production review

The read-only engine tool `review_production` measures a project snapshot.
It returns listening cues without scoring the song or applying edits. The
embedded agent can use it in **Explain**, subject to its plugin restrictions.
The embedded MCP server rejects the result if the live session changes during review.
See [CLI and MCP access](../session.md#przegląd-produkcji).

- `start_beat` and exclusive `end_beat` count quarter notes from zero. The
  default range runs from zero to the project end. Use a nonempty interval
  and `sample_rate` from 8,000 to 384,000 Hz (default 48,000). The body limit
  is 86,400,000 frames, or 30 minutes at the default rate.
- `tail` defaults to true when `end_beat` is absent. An explicit end excludes
  the decay and conflicts with `tail: true`. `frames` includes `tail_frames`.
  Only the overall master and translation meters measure that decay.
- Without `bars_per_section`, one to fifteen internal markers divide the range.
  Otherwise the automatic grid uses at least eight bars per section and widens
  to fit sixteen sections. An explicit step of 1–32 bars overrides markers
  and fails if it would create more than sixteen sections. Grid cuts follow
  the meter from the bar containing the start. Edges can be partial.
  `section_source` is `markers` or `bars`. Zero-frame spans are skipped.

The engine seeks once, then `visit_render_taps` runs the processed master
continuously across cuts. Section meters restart at each cut while effects keep
their state. Include a lead-in when comparing a transition. `master` reports
integrated LUFS, true peak, RMS, crest factor and clipped channel samples
(absolute amplitude at least 1). Each entry in `sections` gives the beat range,
LUFS, signed `delta_lu` from the preceding section, bass RMS, mono and phone
losses and clipping. Compare the first second of the section with the final
second of its predecessor using signed `entry_delta_lu`. This requires at least
one second on each side and measurable loudness in both windows.
A missing measurement is `null`, including the first delta
or a comparison with unavailable LUFS. Check `warnings` before drawing conclusions.

### Translation and audio checks

`translation::TranslationMeter` retains filter state across input blocks.
`finish()` reads a snapshot. Loss compares mean stereo power with power after
folding to `(L + R) / 2`. Identical channels lose 0 dB and a hard pan loses
about 3.01 dB. `phone_loss_db` uses the full stereo reference and a mono signal
filtered to 250 Hz–6 kHz, a small-speaker approximation. The bass path uses an
eighth-order 120 Hz low-pass and removes channel DC. `dc_db` reports the larger
absolute channel mean.

Broadband and phone loss require at least −70 dBFS stereo RMS. Bass loss also
requires bass RMS of at least −70 dBFS and within 20 dB of the full mix.
`bass_correlation` requires each bass channel to clear that gate. The review
maps unavailable readings and level values at the −144 dB floor to `null`.

`checks` selects passages for audition. It reports master clipping first,
otherwise a true peak above 0 dBTP. It checks the largest section losses for
bass and broadband mono separately (over 3.1 dB). Among sections where phone
loss exceeds mono loss by more than 6 dB, it flags the largest phone loss if
it exceeds 9 dB. It also reports the largest absolute adjacent change of at
least 5 LU, keeping the sign to distinguish a break from a lift. A cue without
a beat range can concern the master or its tail.

### Written MIDI evidence

`arrangement` scans complete bars within the requested range, independently of
the audio section cuts. It counts positive-velocity note starts in playing MIDI
clips, clipping gates to the visible clip length. Muted clips and inactive takes
drop out. The scan respects folder and main-output mute and solo paths. It skips
frozen tracks, enabled arpeggiators, playback velocity variation, bypassed or
modulated instruments, and tracks with overlapping multi-point automation.
It also skips inferred drum, kick, bass, percussion and FX roles and names
suggesting sequencers, ostinatos or drones. These are heuristics. Note bends,
pressure, timbre and clip controllers can interrupt a run.

A candidate needs at least eight consecutive bars in one meter, two distinct
attack times per bar on average, three pitches and at least one pitch of MIDI
50 or higher. A run drops out if every bar repeats a figure of at least four
notes half a bar later with matching pitches, onset spacing and lengths.

| Finding | Evidence |
| --- | --- |
| `exact_phrase_repeat` | At least four consecutive statements of a 1–8 bar phrase. Each bar matches in onset offsets, pitches, effective lengths and stored velocities, independent of clip boundaries and note IDs. `repetitions` includes the first statement. |
| `flat_velocity_and_density` | Each bar has the same number of notes (at least three), all at one velocity rounded to MIDI units. Chord voices count separately. |

The scan considers up to 1,024 full bars, the first 256 project tracks, 32,768
clips and 262,144 candidate notes. A track interrupted by a scan limit contributes
no partial finding. `full_bars`, `tracks_analyzed` and `notes_analyzed` describe
coverage. `findings` keeps one passage per track and at most six overall, with
exact repeats first and longer spans first within a kind. `truncated` flags a
scan or output limit. Each finding includes a track ID, beat range, bar count,
note-count and velocity ranges and an audition suggestion. Check linked copies
and automation before editing a phrase. Repetition may carry the hook.
