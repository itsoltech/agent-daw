# Native sound design

## Integration decisions

Keep the existing project format, instrument slot, MIDI schedule and parameter addresses.
Add four IDs to the DSP registry. The original instruments stay available. One non-recursive
Instrument Rack owns four fixed voices and one ordinary sample map. Layer processing precedes
the sum. Track inserts process the sum. The host can automate and modulate the same stable
keys it saves. Factory content is built from registered devices and existing samples.
New sample libraries can supply normal zones with velocity ranges and round-robin groups.
No dependency on a recording session, an external generator, an amplifier or an installer.

## Acceptance checks

- Play Drum Designer from one GM clip and from the pads. Compare soft hits, repeated accents,
  open hat choke and independent attack, shell, wire and ambience settings. Never move MIDI.
- Edit Hybrid Synth pitch, timbre, phase, pitch slides, partials and resonances. Check real
  note releases, sustain and switching while playing. Check legacy render fingerprints.
- Play the Rack through splits, mute, solo and ranged macros. Recall a preset, undo it,
  duplicate it, export dependencies, move it and restore it without original sample paths.
- Compare Vintage modes on the same input at matched loudness. Check silence with generators
  off, dry bypass, bounded peaks, reset and render repeatability.
- Exercise the native editor, browser, automation, desktop, CLI, public and embedded MCP and
  F10. Check read-only advice, revision conflicts and Undo. Keep Knowledge in English.
- Measure render levels, callback allocation, memory and elapsed cost separately from
  listening. Ship original editable examples and matched solo and arrangement comparisons.
  Keep private references out of artifacts, fixtures and history.

## Musical workflow

Start with [After Hours](../../examples/after_hours.cdz). Change the notes and their velocities
in the piano roll. Keep timing edits in that clip. In Drum Designer choose a pad, use Shift
for a softer strike and Ctrl to select silently. Use the GM selector for less common notes.
Strike settings take effect on the next hit. Tone, room and gain also change ringing voices.
The waveform shows one isolated strike. Use the track meters to check the processed level.

Warm Keys combines a synthesized piano and a quieter electric layer. Its second macro moves
the electric level and bell. The preset does not require samples. Layer Bass and Attack and
Body use factory sample zones alongside synthesis. The pad, synth and sample settings
remain editable inside the Rack. Muted layers follow incoming MIDI so releases and round
robins are consistent after unmuting. This consumes CPU even when their faders are silent.
Use the track inserts for shared effects. Layer filters, drive and chorus have fixed slots.

Save under a new name to duplicate a local patch. To transfer an instrument, select
**Export Rack** and choose a parent directory. Share the generated folder intact. It
contains `rack.json` and one float WAV per unique sample. Files are named by digest and
encoded from decoded audio without source tags or paths. Share only cleared audio.
On the receiving Rack choose **Import Rack** and the folder containing the manifest.
The import checks file digests and limits each sample to 128 MiB and the set to 512 MiB.
Copies stay in the local preset library for Redo. A device preset omits the track inserts,
MIDI clips and automation lanes. Use a portable project to include those.

The [F10 guide](../knowledge.md) pairs seven editable exercises with search terms.
Use `list_devices` with `compact` for discovery, then `get_device_info` with `param_query`
and `next_offset` for controls. Macro routes take the published `macro_target_code`.
Use an explicit factory source for isolated sessions. Save selected instruments and
inserts separately with the requested names. A preset file survives project Undo.

## Repeatable checks

```sh
cargo test --locked --release -p cadenza-dsp --test sound_design_rt -- --include-ignored --test-threads=1 --nocapture
cargo test --locked -p cadenza-engine --test no_alloc --test sound_design --test builtin_presets
cargo test --locked -p cadenza-app --test sound_design
cargo test --locked -p cadenza-mcp --test sound_design --test rack_share
cargo test --locked -p agent-daw --test sound_design
cargo test --locked -p cadenza-agent --test codex_session
cargo test --locked -p cadenza-library
python3 tools/music_knowledge/verify.py
```

The [example builder](../../examples/sound_design.rs) creates a fresh set of editable
projects and level-matched excerpts. See [the listening order](../../examples/README.md).
